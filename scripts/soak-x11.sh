#!/usr/bin/env bash
# Run a long open/filter/launch/dismiss lifecycle soak against the native X11
# backend inside a private Xvfb display (never touches the live desktop).
# Tracks RSS, PSS, Private_Dirty, VmHWM, fd count, CPU ticks, and post-soak
# idle stability.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

cycles=${SOAK_CYCLES:-1000}
idle_s=${SOAK_IDLE_SECONDS:-30}
[[ $cycles =~ ^[1-9][0-9]*$ && $idle_s =~ ^[1-9][0-9]*$ ]] || { echo "Expected positive cycles and idle seconds" >&2; exit 2; }
bin=${LILT_TEST_BIN:-$PWD/target/release}
[[ -x $bin/lilt && -x $bin/lilt-ui ]] || { echo "Missing binaries in $bin" >&2; exit 2; }
for tool in Xvfb dbus-run-session gdbus gio timeout python3; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 2; }
done

root=$(mktemp -d "${TMPDIR:-/tmp}/lilt-soak-x11.XXXXXX")
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root"/{run,config,cache,data/applications,empty,state}
chmod 700 "$root/run"

for name in Editor Terminal Files; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/sh "%s/record" %s\n' \
        "$name" "$root" "$name" > "$root/data/applications/$name.desktop"
done
echo 'echo "$1" >> "$HOME/launched"' > "$root/record"

disp=
for c in $(seq 95 140); do
    if [[ ! -e /tmp/.X11-unix/X$c ]]; then disp=:$c; break; fi
done
[[ -n $disp ]] || { echo "No free Xvfb display" >&2; exit 2; }

export HOME="$root" XDG_RUNTIME_DIR="$root/run" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state"
export XDG_DATA_DIRS="$root/empty" LILT_HISTORY="$root/history.sqlite3"
export XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=x11 DISPLAY="$disp" LILT_BACKEND=x11
export MALLOC_ARENA_MAX=2 LC_ALL=C

dbus-run-session -- bash -eu -o pipefail -s -- "$bin" "$cycles" "$idle_s" <<'SESSION'
bin=$1
cycles=$2
idle_s=$3

Xvfb "$DISPLAY" -screen 0 1280x800x24 -ac -noreset +extension RANDR +extension XKB +extension SHAPE +extension XTEST >"$HOME/xvfb.log" 2>&1 &
xvfb=$!
ui=
cleanup() {
    [[ -n $ui ]] && kill "$ui" 2>/dev/null || true
    kill "$xvfb" 2>/dev/null || true
    wait 2>/dev/null || true
}
trap cleanup EXIT
for _ in $(seq 1 100); do [[ -S "/tmp/.X11-unix/X${DISPLAY#:}" ]] && break; sleep 0.03; done

"$bin/lilt-ui" --resident </dev/null >"$HOME/ui.out" 2>"$HOME/ui.err" &
ui=$!
for _ in $(seq 1 100); do
    gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
        -m org.freedesktop.DBus.NameHasOwner local.lilt.Launcher 2>/dev/null | grep -q true && break
    sleep 0.03
done

python3 - "$ui" "$bin/lilt" "$cycles" "$idle_s" "$DISPLAY" "$HOME" <<'PY'
import ctypes, ctypes.util, os, subprocess, sys, time

pid = int(sys.argv[1])
lilt_bin = sys.argv[2]
cycles = int(sys.argv[3])
idle_s = int(sys.argv[4])
disp = sys.argv[5].encode()
home = sys.argv[6]

x11 = ctypes.CDLL(ctypes.util.find_library("X11"))
xtst = ctypes.CDLL(ctypes.util.find_library("Xtst"))
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint)]
x11.XFree.argtypes = [ctypes.c_void_p]
x11.XGetWindowProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long, ctypes.c_int, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ubyte))]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XStringToKeysym.restype = ctypes.c_ulong
x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
x11.XFlush.argtypes = [ctypes.c_void_p]
xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]

dpy = x11.XOpenDisplay(disp)
assert dpy
# Ignore transient BadWindow races when scanning XQueryTree while Lilt destroys a window.
class XError(ctypes.Structure):
    _fields_ = [("type", ctypes.c_int), ("display", ctypes.c_void_p),
                ("resourceid", ctypes.c_ulong), ("serial", ctypes.c_ulong),
                ("error_code", ctypes.c_ubyte), ("request_code", ctypes.c_ubyte)]

errors = []
ERR_CB = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.POINTER(XError))
@ERR_CB
def on_error(display, event):
    err = event.contents
    if (err.error_code, err.request_code) != (3, 20):  # BadWindow on GetProperty
        errors.append((err.error_code, err.request_code))
    return 0
x11.XSetErrorHandler.argtypes = [ERR_CB]
x11.XSetErrorHandler(on_error)
root = x11.XDefaultRootWindow(dpy)
xa_wm_class = x11.XInternAtom(dpy, b"WM_CLASS", 0)
xa_string = 31

def find_lilt():
    r = ctypes.c_ulong()
    p = ctypes.c_ulong()
    children = ctypes.POINTER(ctypes.c_ulong)()
    n = ctypes.c_uint()
    if not x11.XQueryTree(dpy, root, ctypes.byref(r), ctypes.byref(p), ctypes.byref(children), ctypes.byref(n)):
        raise RuntimeError("XQueryTree failed")
    found = 0
    for i in range(n.value):
        w = children[i]
        act_t = ctypes.c_ulong()
        act_f = ctypes.c_int()
        nitems = ctypes.c_ulong()
        bytes_a = ctypes.c_ulong()
        prop = ctypes.POINTER(ctypes.c_ubyte)()
        if x11.XGetWindowProperty(dpy, w, xa_wm_class, 0, 32, 0, xa_string, ctypes.byref(act_t), ctypes.byref(act_f), ctypes.byref(nitems), ctypes.byref(bytes_a), ctypes.byref(prop)) == 0 and prop:
            raw = bytes(prop[:nitems.value])
            x11.XFree(prop)
            if b"lilt" in raw.lower():
                found = w
                break
    if children:
        x11.XFree(children)
    assert not errors, errors
    return found

def tap(sym):
    kc = x11.XKeysymToKeycode(dpy, x11.XStringToKeysym(sym.encode()))
    xtst.XTestFakeKeyEvent(dpy, kc, 1, 0)
    xtst.XTestFakeKeyEvent(dpy, kc, 0, 0)
    x11.XFlush(dpy)

def wait_win(want, timeout=5.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        w = find_lilt()
        if bool(w) == want:
            return w
        time.sleep(0.005)
    raise RuntimeError(f"wait_win({want}) timed out")

def sample(label):
    rss = pss = pdirty = hwm = 0
    with open(f"/proc/{pid}/smaps_rollup") as f:
        for line in f:
            if line.startswith("Rss:"): rss = int(line.split()[1])
            elif line.startswith("Pss:"): pss = int(line.split()[1])
            elif line.startswith("Private_Dirty:"): pdirty = int(line.split()[1])
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmHWM:"): hwm = int(line.split()[1])
    fds = len(os.listdir(f"/proc/{pid}/fd"))
    with open(f"/proc/{pid}/stat") as f:
        s = f.read()
    fields = s.rsplit(") ", 1)[1].split()
    ticks = int(fields[11]) + int(fields[12])
    with open(f"/proc/{pid}/maps") as f:
        memfd = sum(1 for ln in f if "memfd:" in ln)
    assert min(rss, pss, pdirty, hwm) > 0, "invalid memory counters"
    print(f"sample={label} rss_kib={rss} pss_kib={pss} private_dirty_kib={pdirty} vmhwm_kib={hwm} fds={fds} memfd={memfd} ticks={ticks}", flush=True)
    return rss, pss, pdirty, hwm, fds, memfd, ticks

# Record cold-start resources before SQLite and launch helpers are used.
subprocess.check_call([lilt_bin], timeout=5)
wait_win(True)
tap("Escape")
wait_win(False)
time.sleep(0.1)
cold = sample("cold")
b = cold
warmup = min(20, cycles // 5)

t0 = time.monotonic()
open_lat = []
samples = []
launches = 0
for i in range(cycles):
    ts = time.monotonic()
    subprocess.check_call([lilt_bin], timeout=5)
    wait_win(True)
    open_lat.append(int((time.monotonic() - ts) * 1_000_000))
    for ch in ("term" if i % 2 == 0 else "edit"):
        tap(ch)
    if i % 10 == 0:
        tap("Return")
        launches += 1
    else:
        tap("Escape")
    wait_win(False)
    if i + 1 == warmup:
        # Include first-use launch/history allocations in the steady-state baseline.
        time.sleep(0.1)
        b = sample("baseline")
        assert b[4] <= cold[4] and b[5] == 0, "FD or memfd retained during warmup"
    if i in (cycles // 4 - 1, cycles // 2 - 1, (3 * cycles) // 4 - 1):
        samples.append(sample(f"cycle_{i+1}"))
elapsed = time.monotonic() - t0
time.sleep(0.2)
after = sample(f"after_{cycles}")

open_lat.sort()
p50 = open_lat[(len(open_lat) - 1) // 2]
p95 = open_lat[(95 * len(open_lat) + 99) // 100 - 1]
p99 = open_lat[(99 * len(open_lat) + 99) // 100 - 1]
print(f"soak_x11 cycles={cycles} launches={launches} elapsed_s={elapsed:.2f} open_p50_us={p50} open_p95_us={p95} open_p99_us={p99} open_max_us={open_lat[-1]}", flush=True)

# Post-soak idle CPU check.
hz = os.sysconf("SC_CLK_TCK")
t_start = time.monotonic()
ticks_0 = after[6]
time.sleep(idle_s)
t_stop = time.monotonic()
post = sample(f"idle_{idle_s}s")
idle_ticks = post[6] - ticks_0
print(f"idle_check seconds={t_stop - t_start:.2f} cpu_ticks={idle_ticks} cpu_pct={100.0 * idle_ticks / hz / (t_stop - t_start):.4f}", flush=True)

launched_path = os.path.join(home, "launched")
with open(launched_path) as f:
    records = f.read().splitlines()
print(f"launched_records={len(records)} expected={launches}", flush=True)
assert records == ["Terminal"] * launches, f"unexpected launch records: {records}"
# Shared pages can change attribution. Bound growth in KiB at every checkpoint.
for current in samples + [after, post]:
    for idx, (name, limit) in enumerate((("RSS", 1024), ("PSS", 512), ("Private_Dirty", 512), ("VmHWM", 1024))):
        assert current[idx] <= b[idx] + limit, f"{name} grew too much: {b[idx]} -> {current[idx]}"
    assert current[4] <= b[4], f"fd growth: {b[4]} -> {current[4]}"
    assert current[5] == 0, f"memfd retained: {current[5]}"
assert not errors, errors
assert idle_ticks == 0, f"idle CPU not zero: {idle_ticks} ticks"
print(f"X11 soak passed: {cycles} cycles, {launches} launches, zero idle CPU, bounded memory, no FD growth")
PY
SESSION
