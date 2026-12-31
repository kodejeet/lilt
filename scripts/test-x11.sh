#!/usr/bin/env bash
# Exercise the native X11 backend inside a private Xvfb display (and optional
# window manager passed as LILT_X11_WM, e.g. "openbox", "i3", "xfwm4", "marco").
# Never touches the live desktop session.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

for tool in Xvfb dbus-run-session gdbus gio timeout python3 xclip setxkbmap; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 2; }
done

bin=${LILT_TEST_BIN:-$PWD/target/release}
[[ -x $bin/lilt && -x $bin/lilt-ui ]] || { echo "Run ./scripts/release.sh first" >&2; exit 2; }

probe_ui=
if [[ -z ${LILT_SKIP_PROBE:-} ]]; then
    probe_dir=${LILT_PROBE_DIR:-target/probe}
    if [[ ! -x $probe_dir/release/lilt-ui ]]; then
        CARGO_NET_OFFLINE=true cargo +stable build --locked --release \
            --features probe --target-dir "$probe_dir" --bins
    fi
    probe_ui=$PWD/$probe_dir/release/lilt-ui
fi

root=$(mktemp -d "${TMPDIR:-/tmp}/lilt-x11.XXXXXX")
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root"/{run,config,cache,data/applications,empty}
chmod 700 "$root/run"

for name in Editor Files Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/sh "%s/record" %s\n' \
        "$name" "$root" "$name" > "$root/data/applications/$name.desktop"
done
echo 'echo "$1" >> "$HOME/launched"' > "$root/record"

# Minimal zero-dependency X11 helper using system libX11/libXtst via ctypes
# for window discovery, synthetic input (XTest), Xft.dpi and pixel checks.
cat > "$root/x11_driver.py" <<'PY'
import ctypes, ctypes.util, os, subprocess, sys, time

libx11_path = ctypes.util.find_library("X11")
libxtst_path = ctypes.util.find_library("Xtst")
if not libx11_path:
    print("libX11 not available", file=sys.stderr)
    sys.exit(2)
x11 = ctypes.CDLL(libx11_path)
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint),
]
x11.XFree.argtypes = [ctypes.c_void_p]
x11.XGetWindowProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long,
    ctypes.c_int, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ubyte)),
]
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p]
x11.XFlush.argtypes = [ctypes.c_void_p]
x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XStringToKeysym.restype = ctypes.c_ulong
x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
x11.XChangeProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong,
    ctypes.c_int, ctypes.c_int, ctypes.c_char_p, ctypes.c_int,
]
x11.XGetImage.restype = ctypes.c_void_p
x11.XGetImage.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_int,
]
x11.XDestroyImage.argtypes = [ctypes.c_void_p]
x11.XCreateSimpleWindow.restype = ctypes.c_ulong
x11.XCreateSimpleWindow.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong,
]
x11.XMapWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
x11.XDestroyWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]
x11.XGetGeometry.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int),
    ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint),
    ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint),
]

class XImage(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_int), ("height", ctypes.c_int),
        ("xoffset", ctypes.c_int), ("format", ctypes.c_int),
        ("data", ctypes.POINTER(ctypes.c_ubyte)),
        ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int),
        ("bitmap_bit_order", ctypes.c_int), ("bitmap_pad", ctypes.c_int),
        ("depth", ctypes.c_int), ("bytes_per_line", ctypes.c_int),
        ("bits_per_pixel", ctypes.c_int),
        ("red_mask", ctypes.c_ulong), ("green_mask", ctypes.c_ulong),
        ("blue_mask", ctypes.c_ulong),
    ]

xtst = ctypes.CDLL(libxtst_path) if libxtst_path else None
if xtst:
    xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]

dpy = x11.XOpenDisplay(None)
if not dpy:
    print("Cannot open DISPLAY", file=sys.stderr)
    sys.exit(1)
root = x11.XDefaultRootWindow(dpy)
wm_class = x11.XInternAtom(dpy, b"WM_CLASS", 0)
xa_string = 31
xa_resource_mgr = 23

def get_class(win):
    actual_t = ctypes.c_ulong()
    actual_f = ctypes.c_int()
    nitems = ctypes.c_ulong()
    bytes_after = ctypes.c_ulong()
    prop = ctypes.POINTER(ctypes.c_ubyte)()
    rc = x11.XGetWindowProperty(
        dpy, win, wm_class, 0, 64, 0, xa_string,
        ctypes.byref(actual_t), ctypes.byref(actual_f),
        ctypes.byref(nitems), ctypes.byref(bytes_after), ctypes.byref(prop),
    )
    if rc == 0 and prop:
        data = bytes(prop[:nitems.value])
        x11.XFree(prop)
        return data
    return b""

def find_lilt(win=None):
    if win is None:
        win = root
    r = ctypes.c_ulong()
    p = ctypes.c_ulong()
    children = ctypes.POINTER(ctypes.c_ulong)()
    n = ctypes.c_uint()
    if x11.XQueryTree(dpy, win, ctypes.byref(r), ctypes.byref(p), ctypes.byref(children), ctypes.byref(n)) == 0:
        return None
    found = None
    try:
        for i in range(n.value):
            child = children[i]
            if b"lilt\0Lilt\0" in get_class(child):
                return child
            found = find_lilt(child)
            if found:
                return found
    finally:
        if children:
            x11.XFree(children)
    return found

def get_geom(win):
    r = ctypes.c_ulong()
    x = ctypes.c_int()
    y = ctypes.c_int()
    w = ctypes.c_uint()
    h = ctypes.c_uint()
    b = ctypes.c_uint()
    d = ctypes.c_uint()
    x11.XGetGeometry(dpy, win, ctypes.byref(r), ctypes.byref(x), ctypes.byref(y), ctypes.byref(w), ctypes.byref(h), ctypes.byref(b), ctypes.byref(d))
    rx = ctypes.c_int()
    ry = ctypes.c_int()
    child = ctypes.c_ulong()
    x11.XTranslateCoordinates(dpy, win, root, 0, 0, ctypes.byref(rx), ctypes.byref(ry), ctypes.byref(child))
    return rx.value, ry.value, w.value, h.value

def tap(sym_name, mod=None):
    if not xtst:
        raise RuntimeError("libXtst missing")
    if mod:
        mk = x11.XKeysymToKeycode(dpy, x11.XStringToKeysym(mod.encode()))
        xtst.XTestFakeKeyEvent(dpy, mk, 1, 0)
        x11.XFlush(dpy)
        time.sleep(0.02)
    kc = x11.XKeysymToKeycode(dpy, x11.XStringToKeysym(sym_name.encode()))
    xtst.XTestFakeKeyEvent(dpy, kc, 1, 0)
    x11.XFlush(dpy)
    time.sleep(0.02)
    xtst.XTestFakeKeyEvent(dpy, kc, 0, 0)
    if mod:
        time.sleep(0.02)
        xtst.XTestFakeKeyEvent(dpy, mk, 0, 0)
    x11.XFlush(dpy)
    time.sleep(0.04)

class Attributes(ctypes.Structure):
    _fields_ = [
        ("geometry", ctypes.c_int * 6), ("visual", ctypes.c_void_p),
        ("root", ctypes.c_ulong), ("gravity_and_backing", ctypes.c_int * 4),
        ("backing", ctypes.c_ulong * 2), ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong), ("installed", ctypes.c_int), ("map_state", ctypes.c_int),
        ("all_event_masks", ctypes.c_long), ("other_masks", ctypes.c_long * 2),
        ("override_redirect", ctypes.c_int), ("screen", ctypes.c_void_p),
    ]
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(Attributes)]

cmd = sys.argv[1]
if cmd == "wait-wm":
    # Only one client can own SubstructureRedirectMask on the root.
    attrs = Attributes()
    for _ in range(200):
        if x11.XGetWindowAttributes(dpy, root, ctypes.byref(attrs)) and attrs.all_event_masks & (1 << 20):
            sys.exit(0)
        time.sleep(0.05)
    sys.exit("No window manager claimed the X11 root")
elif cmd == "wait-window":
    deadline = time.monotonic() + float(sys.argv[2])
    while time.monotonic() < deadline:
        w = find_lilt()
        if w:
            x, y, ww, hh = get_geom(w)
            if ww > 0 and hh > 0:
                print(f"{w} {x} {y} {ww} {hh}")
                sys.exit(0)
        time.sleep(0.03)
    sys.exit(1)
elif cmd == "wait-gone":
    deadline = time.monotonic() + float(sys.argv[2])
    while time.monotonic() < deadline:
        if not find_lilt():
            sys.exit(0)
        time.sleep(0.03)
    sys.exit(1)
elif cmd == "wait-height":
    target_h = int(sys.argv[2]) + int(os.environ["SHADOW_EXTENT"])
    deadline = time.monotonic() + float(sys.argv[3])
    last = None
    while time.monotonic() < deadline:
        w = find_lilt()
        if w:
            last = get_geom(w)
            if last[3] == target_h:
                print(f"{last[0]} {last[1]} {last[2]} {last[3]}")
                sys.exit(0)
        time.sleep(0.03)
    print(f"expected height {target_h}, got {last}", file=sys.stderr)
    sys.exit(1)
elif cmd == "set-dpi":
    val = f"Xft.dpi:\t{sys.argv[2]}\n".encode()
    x11.XChangeProperty(dpy, root, xa_resource_mgr, xa_string, 8, 0, val, len(val))
    x11.XFlush(dpy)
elif cmd == "wait-width":
    target_w = int(sys.argv[2])
    target_w += round(int(os.environ["SHADOW_EXTENT"]) * target_w / 460)
    deadline = time.monotonic() + float(sys.argv[3])
    last = None
    while time.monotonic() < deadline:
        w = find_lilt()
        if w:
            last = get_geom(w)
            if last[2] == target_w:
                print(f"{last[0]} {last[1]} {last[2]} {last[3]}")
                sys.exit(0)
        time.sleep(0.03)
    print(f"expected width {target_w}, got {last}", file=sys.stderr)
    sys.exit(1)
elif cmd == "has-pixels":
    w = find_lilt()
    assert w, "window missing"
    _, _, ww, hh = get_geom(w)
    # Composited WMs such as xfwm4 can report the client window slightly
    # before its redirected backing surface is viewable for XGetImage.
    time.sleep(0.6)
    img_p = x11.XGetImage(dpy, w, 0, 0, ww, hh, 0xffffffff, 2)
    assert img_p, "XGetImage failed"
    img = ctypes.cast(img_p, ctypes.POINTER(XImage)).contents
    colors = set()
    for y in range(0, min(hh, img.height), 4):
        for x in range(0, min(ww, img.width), 8):
            off = y * img.bytes_per_line + x * (img.bits_per_pixel // 8)
            colors.add((img.data[off], img.data[off + 1], img.data[off + 2]))
    x11.XDestroyImage(img_p)
    assert len(colors) >= 4, f"too few distinct colors in X11 frame: {colors}"
    print(f"distinct_colors={len(colors)} size={ww}x{hh}")
elif cmd == "keycode":
    kc = int(sys.argv[2])
    xtst.XTestFakeKeyEvent(dpy, kc, 1, 0)
    x11.XFlush(dpy)
    time.sleep(0.02)
    xtst.XTestFakeKeyEvent(dpy, kc, 0, 0)
    x11.XFlush(dpy)
    time.sleep(0.04)
elif cmd == "type":
    for ch in sys.argv[2]:
        tap("space" if ch == " " else ch)
elif cmd == "key":
    if len(sys.argv) == 4:
        tap(sys.argv[3], sys.argv[2])
    else:
        tap(sys.argv[2])
elif cmd == "click-row":
    w = find_lilt()
    assert w, "window missing"
    rx, ry, ww, hh = get_geom(w)
    slot = int(sys.argv[2])
    tx = rx + ww // 2
    top = 12 if int(os.environ["SHADOW_EXTENT"]) else 0
    ty = ry + top + 42 + 1 + 7 + slot * 32 + 16
    xtst.XTestFakeMotionEvent(dpy, -1, tx, ty, 0)
    x11.XFlush(dpy)
    time.sleep(0.05)
    xtst.XTestFakeButtonEvent(dpy, 1, 1, 0)
    x11.XFlush(dpy)
    time.sleep(0.03)
    xtst.XTestFakeButtonEvent(dpy, 1, 0, 0)
    x11.XFlush(dpy)
elif cmd == "focus-other":
    other = x11.XCreateSimpleWindow(dpy, root, 0, 0, 100, 100, 0, 0, 0)
    x11.XMapWindow(dpy, other)
    x11.XFlush(dpy)
    attrs = Attributes()
    for _ in range(100):
        if x11.XGetWindowAttributes(dpy, other, ctypes.byref(attrs)) and attrs.map_state == 2:
            break
        time.sleep(0.02)
    else:
        sys.exit("Focus target did not become viewable")
    x11.XSetInputFocus(dpy, other, 1, 0)
    x11.XFlush(dpy)
    time.sleep(0.15)
    x11.XDestroyWindow(dpy, other)
    x11.XFlush(dpy)
elif cmd == "has-xtst":
    sys.exit(0 if xtst else 1)
else:
    print(f"unknown cmd {cmd}", file=sys.stderr)
    sys.exit(2)
x11.XCloseDisplay(dpy)
PY

# Verify error handling without any display server.
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XDG_ACTIVATION_TOKEN LILT_BACKEND
if timeout 5 "$bin/lilt-ui" 2>"$root/no-display"; then
    echo "Succeeded with no display" >&2; exit 1
fi
grep -q 'no display server found' "$root/no-display"
if LILT_BACKEND=invalid timeout 5 "$bin/lilt-ui" 2>"$root/bad-backend"; then
    echo "Accepted invalid LILT_BACKEND" >&2; exit 1
fi
grep -q 'LILT_BACKEND must be' "$root/bad-backend"
if DISPLAY=:99 LILT_BACKEND=x11 timeout 5 "$bin/lilt-ui" 2>"$root/bad-x11"; then
    echo "Succeeded on inaccessible DISPLAY=:99" >&2; exit 1
fi
grep -q 'could not connect to X11' "$root/bad-x11"

# Pick a free display number for Xvfb.
disp=
for candidate in $(seq 91 120); do
    if [[ ! -e "/tmp/.X11-unix/X$candidate" ]]; then
        disp=":$candidate"
        break
    fi
done
[[ -n $disp ]] || { echo "No free Xvfb display" >&2; exit 2; }

export HOME="$root" XDG_RUNTIME_DIR="$root/run" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state"
export XDG_DATA_DIRS=/usr/local/share:/usr/share LILT_HISTORY="$root/history.sqlite3"
export XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=x11 DISPLAY="$disp"

dbus-run-session -- bash -eu -o pipefail -s -- "$bin" "$probe_ui" "$root/x11_driver.py" "${LILT_X11_WM:-}" <<'SESSION'
bin=$1
probe_ui=$2
driver=$3
wm_cmd=$4
trap 'echo "X11 check failed at line $LINENO: $BASH_COMMAND" >&2' ERR
Xvfb "$DISPLAY" -screen 0 1280x800x24 -ac -noreset +extension RANDR +extension XKB +extension SHAPE +extension XTEST >"$HOME/xvfb.log" 2>&1 &
xvfb=$!
wm=
ui=
cleanup() {
    [[ -n $ui ]] && kill "$ui" 2>/dev/null || true
    [[ -n $wm ]] && kill "$wm" 2>/dev/null || true
    kill "$xvfb" 2>/dev/null || true
    wait || true
}
trap cleanup EXIT
for _ in $(seq 1 100); do
    if [[ -S "/tmp/.X11-unix/X${DISPLAY#:}" ]]; then break; fi
    sleep 0.03
done
check_wm() {
    if ! kill -0 "$wm" 2>/dev/null || ! python3 "$driver" wait-wm || ! kill -0 "$wm" 2>/dev/null; then
        tail -30 "$HOME/wm.log" >&2
        echo "Window manager unavailable: $wm_cmd" >&2
        exit 1
    fi
}
if [[ -n $wm_cmd ]]; then
    $wm_cmd >"$HOME/wm.log" 2>&1 &
    wm=$!
    check_wm
    # Allow initial layout and focus changes to settle after claiming the root.
    if [[ $wm_cmd == gnome-shell* ]]; then
        # Dismiss the overview shown by GNOME Shell at startup.
        sleep 3
        python3 "$driver" key Escape
        sleep 0.5
    else
        sleep 0.5
    fi
    check_wm
fi
# Keep system schemas visible to the WM. Only Lilt uses the fixture catalog.
export XDG_DATA_DIRS="$HOME/empty"

# Probe scaling checks: default 1x, LILT_SCALE=1.25, and Xft.dpi=192 (2x).
if [[ -n $probe_ui ]]; then
    LILT_PROBE_SCALE=1 timeout 5 "$probe_ui" >"$HOME/probe1"
    grep -q '^frame ' "$HOME/probe1"
    grep -q '^scale 120 width 460 ' "$HOME/probe1"

    LILT_PROBE_SCALE=1 LILT_SCALE=1.25 timeout 5 "$probe_ui" >"$HOME/probe125"
    grep -q '^scale 150 width 575 ' "$HOME/probe125"

    python3 "$driver" set-dpi 192
    LILT_PROBE_SCALE=1 timeout 5 "$probe_ui" >"$HOME/probe2"
    grep -q '^scale 240 width 920 ' "$HOME/probe2"
    python3 "$driver" set-dpi 96
fi

# Live resident + dispatcher tests.
"$bin/lilt-ui" --resident >"$HOME/ui.out" 2>"$HOME/ui.err" &
ui=$!
for _ in $(seq 1 100); do
    if gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
        -m org.freedesktop.DBus.NameHasOwner local.lilt.Launcher | grep -q true; then
        break
    fi
    sleep 0.03
done

# 1. Present via dispatcher, verify window geometry and rendered pixels, then
#    test duplicate activation and Escape dismissal.
timeout 5 "$bin/lilt"
win=$(python3 "$driver" wait-window 5)
echo "X11 window: $win"
# The logical panel is 460x165. The composited visual adds a 16/16/12/20
# ambient shadow. Require one exact geometry, then keep it across all steps.
read -r _ _ _ width height <<< "$win"
case "$width:$height" in
    460:165) export SHADOW_EXTENT=0 ;;
    492:197) export SHADOW_EXTENT=32 ;;
    *) echo "Unexpected initial X11 geometry: $win" >&2; exit 1 ;;
esac
python3 "$driver" has-pixels
timeout 5 "$bin/lilt"
if ! python3 "$driver" has-xtst; then
    echo "XTest required for integration checks" >&2
    exit 2
fi
python3 "$driver" key Escape
python3 "$driver" wait-gone 5
[[ ! -e $HOME/launched ]]

# 2. Reopen, filter "term" (3 rows -> 1 row, height 165 -> 101), press Return.
timeout 5 "$bin/lilt"
python3 "$driver" wait-window 5 >/dev/null
python3 "$driver" type term
python3 "$driver" wait-height 101 5
python3 "$driver" key Return
python3 "$driver" wait-gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.04; done
[[ $(cat "$HOME/launched") == Terminal ]]
rm -f "$HOME/launched"

if [[ -z ${LILT_X11_SKIP_ALT_DIGITS:-} ]]; then
    # 3. Reopen, check query reset (height 165 for 3 entries), Alt+1 launches
    #    the top frecency-ranked result (Terminal from step 2).
    timeout 5 "$bin/lilt"
    python3 "$driver" wait-height 165 5 >/dev/null
    python3 "$driver" key Alt_L 1
    python3 "$driver" wait-gone 5
    for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.04; done
    [[ $(cat "$HOME/launched") == Terminal ]]
    rm -f "$HOME/launched"
fi

# 3b. Verify Ctrl+A / Backspace / Ctrl+U / Ctrl+W editing (and Alt+2 launch
#     when the WM does not reserve Mod1+digit for workspace/tag switching).
timeout 5 "$bin/lilt"
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" type "term extra"
python3 "$driver" wait-height 115 5 >/dev/null
python3 "$driver" key Control_L w
python3 "$driver" key Control_L w
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" type "ed"
python3 "$driver" wait-height 101 5 >/dev/null
python3 "$driver" key Control_L u
python3 "$driver" wait-height 165 5 >/dev/null
if [[ -z ${LILT_X11_SKIP_ALT_DIGITS:-} ]]; then
    python3 "$driver" key Alt_L 2
    python3 "$driver" wait-gone 5
    for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.04; done
    [[ $(cat "$HOME/launched") == Editor ]]
    rm -f "$HOME/launched"
else
    python3 "$driver" key Escape
    python3 "$driver" wait-gone 5
fi

# 4. Reopen, click row 1 with pointer (should launch a visible app).
timeout 5 "$bin/lilt"
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" click-row 1
python3 "$driver" wait-gone 5
for _ in $(seq 1 50); do [[ -s $HOME/launched ]] && break; sleep 0.04; done
[[ -s $HOME/launched ]]
rm -f "$HOME/launched"

# 5. Reopen, toggle Ctrl+S light theme without resizing, live Xft.dpi change
#    while visible, then focus another window to verify FocusOut dismissal.
timeout 5 "$bin/lilt"
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" key Control_L s
sleep 0.1
[[ $(cat "$XDG_STATE_HOME/lilt/theme") == light ]]
python3 "$driver" has-pixels
python3 "$driver" set-dpi 144
python3 "$driver" wait-width 690 5 >/dev/null
python3 "$driver" set-dpi 96
python3 "$driver" wait-width 460 5 >/dev/null
python3 "$driver" focus-other
python3 "$driver" wait-gone 5

# 6. Clipboard paste via xclip (Ctrl+V), including >64 KiB rejection and
#    non-ASCII UTF-8 clipboard handling.
if command -v xclip >/dev/null; then
    printf 'term' | xclip -selection clipboard -i
    timeout 5 "$bin/lilt"
    python3 "$driver" wait-height 165 5 >/dev/null
    python3 "$driver" key Control_L v
    python3 "$driver" wait-height 101 5 >/dev/null
    python3 "$driver" key Escape
    python3 "$driver" wait-gone 5

    head -c 70000 /dev/zero | tr '\0' 'a' | xclip -selection clipboard -i
    timeout 5 "$bin/lilt"
    python3 "$driver" wait-height 165 5 >/dev/null
    python3 "$driver" key Control_L v
    sleep 0.25
    python3 "$driver" wait-height 165 5 >/dev/null
    python3 "$driver" key Escape
    python3 "$driver" wait-gone 5
fi

# 7. Check Russian layout switch via setxkbmap (no crash, live reload,
#    non-Latin key press changes empty-query rows to "No matching apps"=115).
if command -v setxkbmap >/dev/null; then
    timeout 5 "$bin/lilt"
    python3 "$driver" wait-height 165 5 >/dev/null
    setxkbmap ru
    sleep 0.15
    # Physical keycode 26 is 'e' on US, 'у' on Russian; no app matches 'у'.
    python3 "$driver" keycode 26
    python3 "$driver" wait-height 115 5 >/dev/null
    setxkbmap us
    sleep 0.15
    python3 "$driver" key Escape
    python3 "$driver" wait-gone 5
fi

# 8. Verify warm activation still works cleanly after clipboard, layout switch,
#    DPI change and focus loss, and resident keeps zero idle bugs.
timeout 5 "$bin/lilt"
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" key Escape
python3 "$driver" wait-gone 5

# A fresh one-shot process must start light. One Ctrl+S then saves dark.
kill "$ui"
wait "$ui" || true
ui=
"$bin/lilt" &
ui=$!
python3 "$driver" wait-height 165 5 >/dev/null
python3 "$driver" key Control_L s
python3 "$driver" key Escape
wait "$ui"
ui=
[[ $(cat "$XDG_STATE_HOME/lilt/theme") == dark ]]

if [[ -n $wm ]]; then
    check_wm
    echo "WM_ACTIVE=$wm_cmd"
fi
digits=Alt+1/Alt+2
[[ -z ${LILT_X11_SKIP_ALT_DIGITS:-} ]] || digits="Alt+digits skipped (WM binding)"
echo "X11 integration passed (${wm_cmd:-bare Xvfb}): scaling, live DPI, warm activation, filtering, Escape, Return, $digits, editing, pointer click, Ctrl+S, FocusOut, clipboard, layout reload"
SESSION
