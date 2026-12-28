#!/usr/bin/env bash
# Exercise the launcher in a private headless Mutter session at 100%, 125%,
# 150%, 175% and 200% fractional scales. Does not touch the live desktop session.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

for tool in dbus-run-session mutter python3 timeout; do
    command -v "$tool" >/dev/null || {
        echo "scaling test requires $tool" >&2
        exit 2
    }
done
python3 -c 'import gi; gi.require_version("Gio", "2.0"); from gi.repository import Gio' || {
    echo "scaling test requires python3-gi (Gio)" >&2
    exit 2
}

CARGO_NET_OFFLINE=true cargo +stable build --locked --release \
    --features probe --target-dir target/probe --bins
ui=$PWD/target/probe/release/lilt-ui

root=$(mktemp -d)
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root/run" "$root/config" "$root/data/applications" "$root/empty"
chmod 700 "$root/run"
for name in Editor Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/true\nIcon=utilities-terminal\n' \
        "$name" > "$root/data/applications/$name.desktop"
done

cat > "$root/apply-scale.py" <<'PY'
import sys, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

scale = float(sys.argv[1])
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)

def call(method, params=None):
    return bus.call_sync(
        'org.gnome.Mutter.DisplayConfig',
        '/org/gnome/Mutter/DisplayConfig',
        'org.gnome.Mutter.DisplayConfig',
        method,
        params,
        None,
        Gio.DBusCallFlags.NONE,
        5000,
        None,
    ).unpack()

deadline = time.monotonic() + 5
while True:
    try:
        serial, monitors, logical, _properties = call('GetCurrentState')
        if monitors and logical:
            break
    except GLib.Error:
        if time.monotonic() >= deadline:
            raise
    if time.monotonic() >= deadline:
        raise SystemExit('headless Mutter did not expose a monitor')
    time.sleep(0.05)

connector = monitors[0][0][0]
mode_id = monitors[0][1][0][0]
new_logical = tuple(
    (x, y, scale, transform, primary, [(connector, mode_id, {})])
    for x, y, _old_scale, transform, primary, _specs, _props in logical
)
call(
    'ApplyMonitorsConfig',
    GLib.Variant('(uua(iiduba(ssa{sv}))a{sv})', (serial, 1, new_logical, {})),
)
actual = call('GetCurrentState')[2][0][2]
if abs(actual - scale) > 0.001:
    raise SystemExit(f'requested scale {scale}, compositor reports {actual}')
PY

cat > "$root/session.sh" <<'SH'
set -eu
root=$1
ui=$2
export XDG_RUNTIME_DIR="$root/run"
mutter --headless --wayland --virtual-monitor 2100x1260 --no-x11 \
    >"$root/mutter.out" 2>"$root/mutter.err" &
pid=$!
cleanup() {
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
}
trap cleanup EXIT

for _ in $(seq 1 100); do
    [ -S "$XDG_RUNTIME_DIR/wayland-0" ] && break
    sleep 0.05
done
[ -S "$XDG_RUNTIME_DIR/wayland-0" ] || {
    cat "$root/mutter.err" >&2
    exit 1
}

# Buffer width includes the 16px left + 16px right ambient shadow margin on
# xdg_toplevel (logical panel width / window geometry remains 460px).
while read -r scale expected width; do
    python3 "$root/apply-scale.py" "$scale"
    output=$(env \
        WAYLAND_DISPLAY=wayland-0 \
        XDG_CONFIG_HOME="$root/config" \
        XDG_DATA_HOME="$root/data" \
        XDG_DATA_DIRS="$root/empty" \
        XDG_CURRENT_DESKTOP=GNOME \
        LC_ALL=C \
        LILT_PROBE_GROUP=$$ \
        LILT_PROBE_SCALE=1 \
        LILT_HISTORY="$root/history.sqlite3" \
        timeout 10s "$ui" 2>"$root/probe.err")
    printf '%s\n' "$output" | grep -Eq "^scale $expected width $width height [1-9][0-9]*$" || {
        printf 'scale %s did not render at %s px:\n%s\n' "$scale" "$width" "$output" >&2
        cat "$root/probe.err" >&2
        cat "$root/mutter.err" >&2
        exit 1
    }
    printf '%s\n' "$output" | grep -q '^frame ' || {
        echo "scale $scale produced no frame callback" >&2
        exit 1
    }
    echo "scale $scale: $expected/120, ${width}px wide, frame presented"
done <<'SCALES'
1.0 120 492
1.25 150 615
1.5 180 738
1.75 210 861
2.0 240 984
SCALES
SH

# Suppress the private bus daemon's shutdown diagnostics on stderr.
dbus-run-session -- bash "$root/session.sh" "$root" "$ui"
echo "Scaling test passed: 100%, 125%, 150%, 175% and 200%"
