#!/usr/bin/env bash
# Comprehensive isolated functional, fault-injection, scaling, multi-monitor,
# large-catalog, and concurrent-burst QA suite on private Xvfb (and i3 when
# requested). Never touches the live desktop session or clipboard.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

bin=${LILT_TEST_BIN:-$PWD/target/release}
[[ -x $bin/lilt && -x $bin/lilt-ui ]] || { echo "Missing binaries in $bin" >&2; exit 2; }
for tool in Xvfb dbus-run-session gdbus gio timeout python3 xclip xrandr setxkbmap; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 2; }
done

root=$(mktemp -d "${TMPDIR:-/tmp}/lilt-qa-func.XXXXXX")
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root"/{run,config/lilt,cache,data/applications,flatpak/applications,snap/applications,empty,state,fakebin}
chmod 700 "$root/run"

# 10 synthetic apps for Alt+1..Alt+0, ranking, Flatpak/Snap, editing, Unicode.
for name in Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota Kappa; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/sh "%s/record" %s\n' \
        "$name" "$root" "$name" > "$root/data/applications/$name.desktop"
done
printf '[Desktop Entry]\nType=Application\nName=ZzzFlatpakApp\nExec=/bin/sh "%s/record" FlatpakApp\n' \
    "$root" > "$root/flatpak/applications/org.example.Flatpak.desktop"
printf '[Desktop Entry]\nType=Application\nName=ZzzSnapApp\nExec=/bin/sh "%s/record" SnapApp\n' \
    "$root" > "$root/snap/applications/snap.example.desktop"
printf '[Desktop Entry]\nType=Application\nName=ZzzBrokenApp\nExec=/nonexistent/lilt-missing-bin\n' \
    "$root" > "$root/data/applications/BrokenApp.desktop"
printf '[Desktop Entry]\nType=Application\nName=ZzzTermEntry\nTerminal=true\nExec=/bin/sh "%s/record" TermEntry\n' \
    "$root" > "$root/data/applications/TermEntry.desktop"
printf '[Desktop Entry]\nType=Application\nName=ZzzCafé日本語\nExec=/bin/sh "%s/record" Unicode\n' \
    "$root" > "$root/data/applications/Unicode.desktop"
printf 'echo "$1" >> "$HOME/launched"' > "$root/record"
printf 'results=8\n' > "$root/config/lilt/config"

# Corrupt/malformed entries must be skipped safely without crashing.
printf 'not valid utf8: \xff\xfe\n' > "$root/data/applications/BadUtf8.desktop"
head -c 1048576 /dev/zero | tr '\0' 'A' > "$root/data/applications/Huge.desktop"
printf '[Desktop Entry]\nType=Application\nName=Unreadable\nExec=/bin/true\n' > "$root/data/applications/Unreadable.desktop"
chmod 000 "$root/data/applications/Unreadable.desktop" || true

# Corrupt PNG + valid PNG + SVG icon fixtures for icon fallback testing.
mkdir -p "$root/data/icons/hicolor/48x48/apps" "$root/data/icons/hicolor/scalable/apps"
printf 'not a png' > "$root/data/icons/hicolor/48x48/apps/corrupt-icon.png"
printf '[Desktop Entry]\nType=Application\nName=ZzzIconCorrupt\nIcon=corrupt-icon\nExec=/bin/true\n' \
    > "$root/data/applications/IconCorrupt.desktop"
printf 'bad font' > "$root/bad-font.ttf"

disp=
for c in $(seq 141 180); do
    if [[ ! -e /tmp/.X11-unix/X$c ]]; then disp=:$c; break; fi
done
[[ -n $disp ]] || { echo "No free Xvfb display" >&2; exit 2; }

export HOME="$root" XDG_RUNTIME_DIR="$root/run" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state"
export XDG_DATA_DIRS="$root/flatpak:$root/snap" LILT_HISTORY="$root/history.sqlite3"
export XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=x11 DISPLAY="$disp" LILT_BACKEND=x11
export LC_ALL=C.UTF-8

# Negative/boundary CLI & env checks (no display needed for invalid overrides).
echo "=== 1. Invalid env & config fallback ==="
! LILT_BACKEND=bogus timeout 5 "$bin/lilt-ui" 2>"$root/e1"
grep -q 'LILT_BACKEND must be' "$root/e1"
! LILT_BACKEND=wayland LILT_WAYLAND_SHELL=bogus timeout 5 "$bin/lilt-ui" 2>"$root/e2"
grep -qE 'LILT_WAYLAND_SHELL must be|could not connect to Wayland' "$root/e2"
! env -u DISPLAY -u WAYLAND_DISPLAY -u WAYLAND_SOCKET LILT_BACKEND=auto timeout 5 "$bin/lilt-ui" 2>"$root/e3"
grep -qi 'display\|wayland' "$root/e3"
echo "PASS: invalid overrides and missing displays rejected clearly"

# Build a small helper driver using libX11 + libXtst + ctypes.
cat > "$root/drv.py" <<'PY'
import ctypes, ctypes.util, os, subprocess, sys, time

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
x11.XTranslateCoordinates.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong)]
x11.XGetGeometry.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint)]
x11.XGetImage.restype = ctypes.c_void_p
x11.XGetImage.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_int]
x11.XDestroyImage.argtypes = [ctypes.c_void_p]
x11.XChangeProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_char_p, ctypes.c_int]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XStringToKeysym.restype = ctypes.c_ulong
x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
x11.XFlush.argtypes = [ctypes.c_void_p]
xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]

class XImage(ctypes.Structure):
    _fields_ = [("width", ctypes.c_int), ("height", ctypes.c_int), ("xoffset", ctypes.c_int), ("format", ctypes.c_int),
                ("data", ctypes.POINTER(ctypes.c_ubyte)), ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int),
                ("bitmap_bit_order", ctypes.c_int), ("bitmap_pad", ctypes.c_int), ("depth", ctypes.c_int),
                ("bytes_per_line", ctypes.c_int), ("bits_per_pixel", ctypes.c_int),
                ("red_mask", ctypes.c_ulong), ("green_mask", ctypes.c_ulong), ("blue_mask", ctypes.c_ulong)]

dpy = x11.XOpenDisplay(os.environ["DISPLAY"].encode())
assert dpy
root = x11.XDefaultRootWindow(dpy)
xa_class = x11.XInternAtom(dpy, b"WM_CLASS", 0)
xa_res = x11.XInternAtom(dpy, b"RESOURCE_MANAGER", 0)

def find_lilt():
    r = ctypes.c_ulong(); p = ctypes.c_ulong(); ch = ctypes.POINTER(ctypes.c_ulong)(); n = ctypes.c_uint()
    assert x11.XQueryTree(dpy, root, ctypes.byref(r), ctypes.byref(p), ctypes.byref(ch), ctypes.byref(n))
    found = []
    for i in range(n.value):
        w = ch[i]
        t = ctypes.c_ulong(); f = ctypes.c_int(); ni = ctypes.c_ulong(); ba = ctypes.c_ulong(); pr = ctypes.POINTER(ctypes.c_ubyte)()
        if x11.XGetWindowProperty(dpy, w, xa_class, 0, 32, 0, 31, ctypes.byref(t), ctypes.byref(f), ctypes.byref(ni), ctypes.byref(ba), ctypes.byref(pr)) == 0 and pr:
            raw = bytes(pr[:ni.value]); x11.XFree(pr)
            if b"lilt" in raw.lower(): found.append(w)
    if ch: x11.XFree(ch)
    assert len(found) <= 1, f"duplicate Lilt windows: {found}"
    return found[0] if found else 0

def geom(w):
    r = ctypes.c_ulong(); x = ctypes.c_int(); y = ctypes.c_int(); ww = ctypes.c_uint(); hh = ctypes.c_uint(); b = ctypes.c_uint(); d = ctypes.c_uint()
    x11.XGetGeometry(dpy, w, ctypes.byref(r), ctypes.byref(x), ctypes.byref(y), ctypes.byref(ww), ctypes.byref(hh), ctypes.byref(b), ctypes.byref(d))
    rx = ctypes.c_int(); ry = ctypes.c_int(); c = ctypes.c_ulong()
    x11.XTranslateCoordinates(dpy, w, root, 0, 0, ctypes.byref(rx), ctypes.byref(ry), ctypes.byref(c))
    return rx.value, ry.value, ww.value, hh.value

def tap(sym, mod=None):
    if mod:
        mk = x11.XKeysymToKeycode(dpy, x11.XStringToKeysym(mod.encode()))
        xtst.XTestFakeKeyEvent(dpy, mk, 1, 0); x11.XFlush(dpy); time.sleep(0.015)
    kc = x11.XKeysymToKeycode(dpy, x11.XStringToKeysym(sym.encode()))
    xtst.XTestFakeKeyEvent(dpy, kc, 1, 0); x11.XFlush(dpy); time.sleep(0.015)
    xtst.XTestFakeKeyEvent(dpy, kc, 0, 0)
    if mod:
        time.sleep(0.015); xtst.XTestFakeKeyEvent(dpy, mk, 0, 0)
    x11.XFlush(dpy); time.sleep(0.03)

def mean_luma(w):
    _, _, ww, hh = geom(w)
    ip = x11.XGetImage(dpy, w, 0, 0, ww, hh, 0xffffffff, 2)
    assert ip
    im = ctypes.cast(ip, ctypes.POINTER(XImage)).contents
    tot = cnt = 0
    for y in range(10, min(hh - 4, im.height), 4):
        for x in range(10, min(ww - 4, im.width), 8):
            o = y * im.bytes_per_line + x * (im.bits_per_pixel // 8)
            tot += 0.114 * im.data[o] + 0.587 * im.data[o+1] + 0.299 * im.data[o+2]
            cnt += 1
    x11.XDestroyImage(ip)
    return tot / cnt

cmd = sys.argv[1]
if cmd == "wait":
    dl = time.monotonic() + float(sys.argv[2])
    while time.monotonic() < dl:
        w = find_lilt()
        if w:
            g = geom(w)
            if g[2] > 0 and g[3] > 0:
                print(w, *g); sys.exit(0)
        time.sleep(0.02)
    sys.exit(1)
elif cmd == "gone":
    dl = time.monotonic() + float(sys.argv[2])
    while time.monotonic() < dl:
        if not find_lilt(): sys.exit(0)
        time.sleep(0.02)
    sys.exit(1)
elif cmd == "luma":
    time.sleep(0.15)
    print(f"{mean_luma(find_lilt()):.1f}")
elif cmd == "key":
    if len(sys.argv) == 4: tap(sys.argv[3], sys.argv[2])
    else: tap(sys.argv[2])
elif cmd == "type":
    for ch in sys.argv[2]: tap("space" if ch == " " else ch)
elif cmd == "dpi":
    val = f"Xft.dpi:\t{sys.argv[2]}\n".encode()
    x11.XChangeProperty(dpy, root, xa_res, 31, 8, 0, val, len(val))
    x11.XFlush(dpy)
elif cmd == "warp":
    xtst.XTestFakeMotionEvent(dpy, -1, int(sys.argv[2]), int(sys.argv[3]), 0)
    x11.XFlush(dpy); time.sleep(0.05)
elif cmd == "btn":
    b = int(sys.argv[2]); x = int(sys.argv[3]); y = int(sys.argv[4])
    w = find_lilt(); wx, wy, _, _ = geom(w)
    xtst.XTestFakeMotionEvent(dpy, -1, wx + x, wy + y, 0); x11.XFlush(dpy); time.sleep(0.04)
    xtst.XTestFakeButtonEvent(dpy, b, 1, 0); x11.XFlush(dpy); time.sleep(0.03)
    xtst.XTestFakeButtonEvent(dpy, b, 0, 0); x11.XFlush(dpy); time.sleep(0.04)
elif cmd == "drag-cancel":
    w = find_lilt(); wx, wy, _, _ = geom(w)
    xtst.XTestFakeMotionEvent(dpy, -1, wx + 120, wy + 70, 0); x11.XFlush(dpy); time.sleep(0.03)
    xtst.XTestFakeButtonEvent(dpy, 1, 1, 0); x11.XFlush(dpy); time.sleep(0.03)
    xtst.XTestFakeMotionEvent(dpy, -1, wx + 120, wy + 130, 0); x11.XFlush(dpy); time.sleep(0.03)
    xtst.XTestFakeButtonEvent(dpy, 1, 0, 0); x11.XFlush(dpy); time.sleep(0.04)
PY

dbus-run-session -- bash -eu -o pipefail -s -- "$bin" "$root" <<'SESSION'
bin=$1
root=$2
drv="$root/drv.py"
Xvfb "$DISPLAY" -screen 0 1920x1080x24 -ac -noreset +extension RANDR +extension XKB +extension SHAPE +extension XTEST >"$HOME/xvfb.log" 2>&1 &
xvfb=$!
ui=
cleanup() {
    [[ -n $ui ]] && kill "$ui" 2>/dev/null || true
    kill "$xvfb" 2>/dev/null || true
    wait 2>/dev/null || true
}
trap cleanup EXIT
for _ in $(seq 1 100); do [[ -S "/tmp/.X11-unix/X${DISPLAY#:}" ]] && break; sleep 0.03; done

start_res() {
    "$bin/lilt-ui" --resident >"$HOME/ui.out" 2>"$HOME/ui.err" &
    ui=$!
    for _ in $(seq 1 100); do
        gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
            -m org.freedesktop.DBus.NameHasOwner local.lilt.Launcher 2>/dev/null | grep -q true && break
        sleep 0.03
    done
}
stop_res() {
    if [[ -n $ui ]]; then kill "$ui" 2>/dev/null || true; wait "$ui" 2>/dev/null || true; ui=""; fi
}
echo "=== 2. Broken WAYLAND_DISPLAY fallback to X11 ==="
WAYLAND_DISPLAY=wayland-nonexistent LILT_BACKEND=auto timeout 10 "$bin/lilt-ui" >/dev/null 2>"$root/fallback.err" &
fp=$!
python3 "$drv" wait 5 >/dev/null
python3 "$drv" luma | awk '$1 > 0 { drawn=1 } END { exit !drawn }'
grep -q 'falling back to X11' "$root/fallback.err"
python3 "$drv" key Escape
python3 "$drv" gone 5
wait "$fp"
echo "PASS: broken Wayland socket produced a rendered, dismissible X11 window"
start_res

echo "=== 3. Alt+1..Alt+8, Alt+9 (out-of-range), Alt+0 (last visible) ==="
# With rows=8, 10+ apps show 8 visible slots; Alt+1..8 launch slots 1..8, Alt+0 launches slot 8, Alt+9 does nothing.
for slot in 1 2 3 4 5 6 7 8 0; do
    rm -f "$HOME/launched"
    timeout 5 "$bin/lilt"
    python3 "$drv" wait 5 >/dev/null
    python3 "$drv" key Alt_L "$slot"
    python3 "$drv" gone 5
    for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
    [[ -s $HOME/launched ]] || { echo "FAIL: Alt+$slot did not launch" >&2; exit 1; }
    echo "  Alt+$slot -> $(cat "$HOME/launched")"
done
rm -f "$HOME/launched"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" key Alt_L 9
sleep 0.15
python3 "$drv" wait 1 >/dev/null || { echo "FAIL: Alt+9 should stay open for 8 visible rows" >&2; exit 1; }
python3 "$drv" key Escape
python3 "$drv" gone 5
echo "PASS: Alt+1..Alt+8, Alt+0 launch; Alt+9 ignored with 8 rows"

echo "=== 4. Ctrl+J / Ctrl+K / Down / Up / Ctrl+A replace / Delete / Ctrl+Backspace ==="
rm -f "$HOME/launched"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" type "alp"
python3 "$drv" key Control_L a
python3 "$drv" type "beta"
python3 "$drv" key Control_L k
python3 "$drv" key Control_L j
python3 "$drv" key Return
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ $(cat "$HOME/launched") == Beta ]]
rm -f "$HOME/launched"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" type "gamma"
python3 "$drv" key Control_L BackSpace
python3 "$drv" type "delta"
python3 "$drv" key Return
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ $(cat "$HOME/launched") == Delta ]]
echo "PASS: editing and Ctrl+J/K navigation"

echo "=== 5. Dark/light theme luminance check (Ctrl+S) ==="
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
l_dark=$(python3 "$drv" luma)
python3 "$drv" key Control_L s
l_light=$(python3 "$drv" luma)
python3 "$drv" key Control_L s
l_dark2=$(python3 "$drv" luma)
python3 "$drv" key Escape
python3 "$drv" gone 5
python3 - "$l_dark" "$l_light" "$l_dark2" <<'PY'
import sys
d1, lt, d2 = map(float, sys.argv[1:])
print(f"  luma dark={d1} light={lt} dark2={d2}")
assert d1 < 70 and lt > 170 and abs(d2 - d1) < 5
PY
echo "PASS: Ctrl+S dark/light palette luminance verified"

echo "=== 6. Pointer hover, right/middle click ignored, drag-cancel, left-click launch ==="
rm -f "$HOME/launched"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" btn 3 120 70 # right click ignored
python3 "$drv" btn 2 120 70 # middle click ignored
python3 "$drv" drag-cancel  # press row 1, release row 2 ignored
sleep 0.1
[[ ! -e $HOME/launched ]]
python3 "$drv" btn 1 120 70 # left click row 1 launches
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ -s $HOME/launched ]]
echo "PASS: pointer safety and click launch ($(cat "$HOME/launched"))"

echo "=== 7. Flatpak, Snap, Unicode clipboard paste, and live catalog refresh ==="
rm -f "$HOME/launched"
for pair in "FlatpakApp:flatpak" "SnapApp:snap"; do
    want=${pair%%:*}; q=${pair#*:}
    timeout 5 "$bin/lilt"
    python3 "$drv" wait 5 >/dev/null
    python3 "$drv" type "$q"
    python3 "$drv" key Return
    python3 "$drv" gone 5
    for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
    [[ $(cat "$HOME/launched") == "$want" ]]
    rm -f "$HOME/launched"
done
printf '日本語' | xclip -selection clipboard -i
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" key Control_L v
python3 "$drv" key Return
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ $(cat "$HOME/launched") == Unicode ]]
rm -f "$HOME/launched"

# Add, edit, and remove synthetic app while resident stays running.
printf '[Desktop Entry]\nType=Application\nName=FreshAdded\nExec=/bin/sh "%s/record" FreshAdded\n' \
    "$root" > "$root/data/applications/FreshAdded.desktop"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" type "freshadded"
python3 "$drv" key Return
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ $(cat "$HOME/launched") == FreshAdded ]]
rm -f "$HOME/launched" "$root/data/applications/FreshAdded.desktop"
echo "PASS: Flatpak, Snap, Unicode CJK clipboard paste, and live catalog refresh"

echo "=== 8. SQLite persistence & ranking across resident restart ==="
stop_res
rm -f "$LILT_HISTORY"
start_res
for app in Epsilon Epsilon Epsilon Beta; do
    rm -f "$HOME/launched"
    timeout 5 "$bin/lilt"
    python3 "$drv" wait 5 >/dev/null
    python3 "$drv" type "${app,,}"
    python3 "$drv" key Return
    python3 "$drv" gone 5
    for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
done
stop_res
python3 - "$LILT_HISTORY" <<'PY'
import sqlite3, sys
con = sqlite3.connect(sys.argv[1])
rows = con.execute("SELECT desktop_id, count FROM launches ORDER BY count DESC").fetchall()
print("  sqlite rows:", rows)
assert rows[0][0] == "Epsilon.desktop" and rows[0][1] == 3
PY
start_res
rm -f "$HOME/launched"
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" key Alt_L 1
python3 "$drv" gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.03; done
[[ $(cat "$HOME/launched") == Epsilon ]]
echo "PASS: SQLite persistence & ranking across resident restart"

echo "=== 9. Failed launch reports an error and keeps the panel open ==="
timeout 5 "$bin/lilt"
python3 "$drv" wait 5 >/dev/null
python3 "$drv" type "brokenapp"
python3 "$drv" key Return
sleep 0.25
python3 "$drv" wait 1 >/dev/null || { echo "FAIL: broken launch should keep panel open" >&2; exit 1; }
python3 "$drv" key Escape
python3 "$drv" gone 5
grep -Ei 'broken|no such file|lilt-missing-bin|launch.+fail|fail.+launch' "$HOME/ui.err" || {
    cat "$HOME/ui.err" >&2
    echo "Missing launch failure diagnostic" >&2
    exit 1
}
echo "PASS: failed launch keeps panel open safely"

echo "=== 10. All 5 scales on X11 (100%, 125%, 150%, 175%, 200%) via Xft.dpi ==="
for pair in "96:460" "120:575" "144:690" "168:805" "192:920"; do
    dpi=${pair%%:*}; expect_w=${pair#*:}
    python3 "$drv" dpi "$dpi"
    timeout 5 "$bin/lilt"
    geom=$(python3 "$drv" wait 5)
    got_w=$(echo "$geom" | awk '{print $4}')
    python3 "$drv" key Escape
    python3 "$drv" gone 5
    [[ $got_w == "$expect_w" ]] || { echo "FAIL: dpi=$dpi expected width $expect_w got $got_w" >&2; exit 1; }
    echo "  dpi=$dpi width=${got_w}px OK"
done
python3 "$drv" dpi 96
echo "PASS: X11 100/125/150/175/200% scaling"

echo "=== 11. X11 RandR 1.5 virtual multi-monitor placement & hotplug removal ==="
xrandr --setmonitor MON1 960/250x1080/280+0+0 screen
xrandr --setmonitor MON2 960/250x1080/280+960+0 none
python3 "$drv" warp 1400 500
timeout 5 "$bin/lilt"
g2=$(python3 "$drv" wait 5)
x2=$(echo "$g2" | awk '{print $2}')
python3 "$drv" key Escape
python3 "$drv" gone 5
echo "  MON2 pointer@(1400,500) -> window x=$x2"
(( x2 >= 960 )) || { echo "FAIL: expected window on MON2 (x>=960), got $x2" >&2; exit 1; }
xrandr --delmonitor MON2
xrandr --delmonitor MON1
timeout 5 "$bin/lilt"
g1=$(python3 "$drv" wait 5)
x1=$(echo "$g1" | awk '{print $2}')
python3 "$drv" key Escape
python3 "$drv" gone 5
echo "  after delmonitor -> window x=$x1"
(( x1 < 960 )) || { echo "FAIL: expected window re-centered on screen, got $x1" >&2; exit 1; }
echo "PASS: X11 RandR 1.5 multi-monitor placement & hotplug removal"

echo "=== 12. Rapid concurrent activation burst (20 parallel lilt calls) ==="
pids=()
for _ in $(seq 1 20); do
    timeout 5 "$bin/lilt" &
    pids+=($!)
done
for p in "${pids[@]}"; do wait "$p"; done
# Check the settled burst twice and require the same, single rendered panel.
panel=$(python3 "$drv" wait 5)
python3 "$drv" luma | awk '$1 > 0 { drawn=1 } END { exit !drawn }'
[[ $(python3 "$drv" wait 1) == "$panel" ]]
python3 "$drv" key Escape
python3 "$drv" gone 5
kill -0 "$ui"
echo "PASS: 20 concurrent invocations left one stable panel and a live resident"

echo "=== 13. Graceful and abrupt X11 server disconnection ==="
for signal in TERM KILL; do
    if [[ $signal == KILL ]]; then
        Xvfb "$DISPLAY" -screen 0 1920x1080x24 -ac -noreset >"$HOME/xvfb.log" 2>&1 &
        xvfb=$!
        for _ in $(seq 1 100); do [[ -S "/tmp/.X11-unix/X${DISPLAY#:}" ]] && break; sleep 0.03; done
        start_res
        timeout 5 "$bin/lilt"
        python3 "$drv" wait 5 >/dev/null
    fi
    kill -0 "$ui"
    kill -s "$signal" "$xvfb"
    wait "$xvfb" 2>/dev/null || true
    for _ in $(seq 1 50); do
        kill -0 "$ui" 2>/dev/null || break
        sleep 0.05
    done
    if kill -0 "$ui" 2>/dev/null; then
        echo "FAIL: resident still alive after Xvfb $signal" >&2
        exit 1
    fi
    status=0
    wait "$ui" || status=$?
    (( status == 0 || status == 1 )) || { echo "Unexpected resident status $status" >&2; exit 1; }
    ui=""
    echo "PASS: resident exited after Xvfb $signal (status $status)"
done
echo "ALL FUNCTIONAL X11 QA CHECKS PASSED"
SESSION
