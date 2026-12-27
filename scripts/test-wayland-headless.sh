#!/usr/bin/env bash
# Provide an isolated seat for the first-frame keyboard and pointer assertions.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
mkdir -p "$root"/{home,config,cache,state,data,run}
chmod 700 "$root/run"
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
export HOME="$root/home" XDG_RUNTIME_DIR="$root/run" XDG_CURRENT_DESKTOP=GNOME
export XDG_CONFIG_HOME="$root/config" XDG_CACHE_HOME="$root/cache"
export XDG_STATE_HOME="$root/state" XDG_DATA_HOME="$root/data"
unset DISPLAY WAYLAND_SOCKET WAYLAND_DISPLAY XAUTHORITY XDG_ACTIVATION_TOKEN LILT_BACKEND
dbus-run-session -- bash -eu -s -- "$root" <<'SESSION'
root=$1
mutter --headless --wayland --no-x11 --virtual-monitor 1920x1080 >"$root/mutter.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
for _ in {1..120}; do [[ -S $XDG_RUNTIME_DIR/wayland-0 ]] && break; sleep .05; done
[[ -S $XDG_RUNTIME_DIR/wayland-0 ]] || { cat "$root/mutter.log" >&2; exit 1; }
export WAYLAND_DISPLAY=wayland-0 LILT_HISTORY="$root/history.sqlite3"
python3 - <<'PY'
import subprocess
import time
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
service = "org.gnome.Mutter.RemoteDesktop"

def call(path, interface, method, args=None):
    return bus.call_sync(service, path, interface, method, args, None,
                         Gio.DBusCallFlags.NONE, 5000, None).unpack()

path, = call("/org/gnome/Mutter/RemoteDesktop", service, "CreateSession")
session = service + ".Session"
call(path, session, "Start")
try:
    # Mutter creates each virtual device lazily on the first input event.
    call(path, session, "NotifyPointerMotionRelative", GLib.Variant("(dd)", (2., 2.)))
    for pressed in (True, False):
        call(path, session, "NotifyKeyboardKeycode", GLib.Variant("(ub)", (42, pressed)))
    time.sleep(0.3)
    subprocess.run(["bash", "scripts/test-wayland.sh"], check=True)
finally:
    call(path, session, "Stop")
PY
SESSION
