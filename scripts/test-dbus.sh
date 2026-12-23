#!/usr/bin/env bash
# Exercise the dispatcher and resident service on a real session bus in a
# private headless Mutter session. Uses the probe binaries (private bus name,
# hide after first frame, no launches) so it never touches the live desktop.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

for tool in dbus-run-session mutter python3 timeout; do
    command -v "$tool" >/dev/null || {
        echo "D-Bus integration test requires $tool" >&2
        exit 2
    }
done
command -v gdbus >/dev/null || {
    echo "D-Bus integration test requires gdbus" >&2
    exit 2
}

CARGO_NET_OFFLINE=true cargo +stable build --locked --release \
    --features probe --target-dir target/probe --bins
ui=$PWD/target/probe/release/lilt-ui
dispatch=$PWD/target/probe/release/lilt

root=$(mktemp -d)
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root/run" "$root/config" "$root/data/applications" "$root/empty"
chmod 700 "$root/run"
for name in Editor Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/true\n' \
        "$name" > "$root/data/applications/$name.desktop"
done

cat > "$root/fake-error-service.py" <<'PY'
import os, sys, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

group = sys.argv[1]
ready = sys.argv[2]
app_id = f'local.lilt.Launcher.Probe.p{group}'
path = '/' + app_id.replace('.', '/')
xml = '''<node>
  <interface name="org.freedesktop.Application">
    <method name="Activate">
      <arg type="a{sv}" name="platform_data" direction="in"/>
    </method>
  </interface>
</node>'''

def on_call(conn, sender, object_path, interface, method, params, invocation):
    if interface == 'org.freedesktop.Application' and method == 'Activate':
        invocation.return_dbus_error(
            'org.freedesktop.DBus.Error.AccessDenied', 'test denied activation')
    else:
        invocation.return_dbus_error(
            'org.freedesktop.DBus.Error.UnknownMethod', 'unexpected call')

def on_acquired(connection, name):
    connection.register_object(
        path,
        Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0],
        on_call,
        None,
        None)
    open(ready, 'w').close()

Gio.bus_own_name(
    Gio.BusType.SESSION,
    app_id,
    Gio.BusNameOwnerFlags.NONE,
    on_acquired,
    lambda *_: None,
    lambda *_: os._exit(1))
GLib.MainLoop().run()
PY

cat > "$root/reject-auth.py" <<'PY'
import os, socket, sys, time
path = sys.argv[1]
try:
    os.unlink(path)
except FileNotFoundError:
    pass
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(path)
server.listen(8)
server.settimeout(1.0)
end = time.monotonic() + 30
while time.monotonic() < end:
    try:
        conn, _ = server.accept()
    except socket.timeout:
        continue
    try:
        conn.recv(4096)
        conn.sendall(b'REJECTED EXTERNAL\r\n')
    finally:
        conn.close()
PY

cat > "$root/session.sh" <<'SH'
set -eu
root=$1
ui=$2
dispatch=$3
export XDG_RUNTIME_DIR="$root/run"
mutter --headless --wayland --no-x11 --virtual-monitor 1920x1080 \
    >"$root/mutter.out" 2>"$root/mutter.err" &
mutter_pid=$!
helpers=""
cleanup() {
    [ -n "$helpers" ] && kill $helpers 2>/dev/null || true
    kill "$mutter_pid" 2>/dev/null || true
    wait "$mutter_pid" 2>/dev/null || true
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

export WAYLAND_DISPLAY=wayland-0
export XDG_CONFIG_HOME="$root/config"
export XDG_DATA_HOME="$root/data"
export XDG_DATA_DIRS="$root/empty"
export XDG_CURRENT_DESKTOP=GNOME
export LC_ALL=C
export LILT_HISTORY="$root/history.sqlite3"
export LILT_PROBE_GROUP=$$

wait_for_line() {
    local file=$1 pattern=$2 count=${3:-1}
    for _ in $(seq 1 200); do
        if [ "$(grep -c -- "$pattern" "$file" 2>/dev/null || true)" -ge "$count" ]; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}
fail() {
    echo "D-Bus integration test failed: $1" >&2
    for file in "$root"/*.out "$root"/*.err; do
        [ -f "$file" ] || continue
        echo "--- $file" >&2
        sed -n '1,60p' "$file" >&2
    done
    exit 1
}
name="local.lilt.Launcher.Probe.p$$"
path="/local/lilt/Launcher/Probe/p$$"

# No resident: dispatcher falls back to a one-shot UI presentation.
timeout 10s "$dispatch" >"$root/fallback.out" 2>"$root/fallback.err" ||
    fail "dispatcher fallback exec failed"
grep -q '^frame ' "$root/fallback.out" || fail "fallback exec produced no frame"

# Unreachable or malformed bus address: dispatcher still falls back cleanly.
DBUS_SESSION_BUS_ADDRESS="unix:path=$root/missing-bus" \
    timeout 10s "$dispatch" >"$root/missing-bus.out" 2>"$root/missing-bus.err" ||
    fail "missing-bus fallback exec failed"
grep -q '^frame ' "$root/missing-bus.out" || fail "missing-bus fallback produced no frame"
DBUS_SESSION_BUS_ADDRESS="not-a-bus-address" \
    timeout 10s "$dispatch" >"$root/bad-address.out" 2>"$root/bad-address.err" ||
    fail "malformed-address fallback exec failed"
grep -q '^frame ' "$root/bad-address.out" || fail "malformed-address fallback produced no frame"

# Rejected authentication is a transport failure and also falls back.
python3 "$root/reject-auth.py" "$root/reject-bus" &
helpers="$!"
for _ in $(seq 1 100); do
    [ -S "$root/reject-bus" ] && break
    sleep 0.05
done
[ -S "$root/reject-bus" ] || fail "rejected-auth fake bus did not start"
DBUS_SESSION_BUS_ADDRESS="unix:path=$root/reject-bus" \
    timeout 10s "$dispatch" >"$root/reject.out" 2>"$root/reject.err" ||
    fail "rejected-auth fallback exec failed"
grep -q '^frame ' "$root/reject.out" || fail "rejected-auth fallback produced no frame"

# Rejected bus authentication also fails a resident before presenting.
if DBUS_SESSION_BUS_ADDRESS="unix:path=$root/reject-bus" \
    timeout 10s "$ui" --resident >"$root/reject-ui.out" 2>"$root/reject-ui.err"; then
    fail "resident unexpectedly started with rejected bus authentication"
fi
grep -q 'session bus authentication' "$root/reject-ui.err" ||
    fail "resident rejected-auth error was unclear"
if grep -q '^frame ' "$root/reject-ui.out"; then
    fail "resident produced a frame despite rejected bus authentication"
fi
kill "$helpers" 2>/dev/null || true
wait "$helpers" 2>/dev/null || true
helpers=""

# A resident with no reachable session bus fails clearly before presenting.
if DBUS_SESSION_BUS_ADDRESS="unix:path=$root/missing-bus" \
    timeout 10s "$ui" --resident >"$root/no-bus-ui.out" 2>"$root/no-bus-ui.err"; then
    fail "resident unexpectedly started without a session bus"
fi
grep -q 'could not connect to the session bus' "$root/no-bus-ui.err" ||
    fail "resident missing-bus error was unclear"

# Start a resident on the real session bus and wait for its name.
"$ui" --resident >"$root/resident.out" 2>"$root/resident.err" &
resident=$!
trap 'kill "$resident" 2>/dev/null || true; wait "$resident" 2>/dev/null || true; cleanup' EXIT
wait_for_line "$root/resident.out" '^ready$' || fail "resident never became ready"
for _ in $(seq 1 100); do
    gdbus call --session --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.NameHasOwner \
        "$name" 2>/dev/null | grep -q 'true' && break
    sleep 0.05
done
gdbus call --session --dest org.freedesktop.DBus \
    --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.NameHasOwner \
    "$name" | grep -q 'true' || fail "resident did not own $name"

# The persistent name serves Peer, Introspectable and Application methods.
gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.DBus.Peer.Ping >/dev/null ||
    fail "resident Ping failed"
gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.DBus.Peer.GetMachineId >/dev/null ||
    fail "resident GetMachineId failed"
gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.DBus.Introspectable.Introspect |
    grep -q 'org.freedesktop.Application' ||
    fail "resident Introspect omitted the Application interface"
if gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.Application.NotAMethod \
    >"$root/unknown.out" 2>"$root/unknown.err"; then
    fail "resident accepted an unknown method"
fi
grep -q 'UnknownMethod' "$root/unknown.err" || fail "unknown-method error was unclear"

# Direct D-Bus activation wakes the resident's Wayland loop.
gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.Application.Activate '{}' >/dev/null ||
    fail "direct Activate failed"
wait_for_line "$root/resident.out" '^frame ' 1 ||
    fail "direct Activate produced no frame"
kill -0 "$resident" 2>/dev/null || fail "resident exited after direct Activate"

# Dispatcher activation succeeds and leaves the resident alive.
timeout 5s "$dispatch" || fail "dispatcher activation failed"
wait_for_line "$root/resident.out" '^frame ' 2 ||
    fail "dispatcher activation produced no frame"
kill -0 "$resident" 2>/dev/null || fail "resident exited after dispatcher activation"

# A second resident is rejected and does not disturb the first.
if timeout 10s "$ui" --resident >"$root/second.out" 2>"$root/second.err"; then
    fail "second resident unexpectedly succeeded"
fi
grep -q 'already owned' "$root/second.err" || fail "second resident error was unclear"
kill -0 "$resident" 2>/dev/null || fail "first resident died after second startup"
timeout 5s "$dispatch" || fail "dispatcher activation after duplicate failed"
wait_for_line "$root/resident.out" '^frame ' 3 ||
    fail "activation after duplicate produced no frame"

# A reachable non-absent application error fails instead of launching a one-shot.
fake_group=$(( $$ + 1 ))
python3 "$root/fake-error-service.py" "$fake_group" "$root/fake.ready" \
    >"$root/fake.out" 2>"$root/fake.err" &
helpers="$!"
for _ in $(seq 1 100); do
    [ -f "$root/fake.ready" ] && break
    sleep 0.05
done
[ -f "$root/fake.ready" ] || fail "fake error service did not acquire its name"
if LILT_PROBE_GROUP="$fake_group" timeout 5s "$dispatch" \
    >"$root/activation-error.out" 2>"$root/activation-error.err"; then
    fail "dispatcher ignored a non-absent D-Bus activation error"
fi
grep -q 'resident activation failed' "$root/activation-error.err" ||
    fail "activation error was not reported"
grep -q 'AccessDenied' "$root/activation-error.err" ||
    fail "activation error omitted the D-Bus error name"
if grep -q '^frame ' "$root/activation-error.out"; then
    fail "activation error unexpectedly fell back to a one-shot"
fi
kill "$helpers" 2>/dev/null || true
wait "$helpers" 2>/dev/null || true
helpers=""

# Shut the resident down cleanly.
kill "$resident"
wait "$resident" 2>/dev/null || true
trap cleanup EXIT

echo "D-Bus integration test passed: fallback, resident activation, duplicate and errors"
SH

timeout 120s dbus-run-session -- bash "$root/session.sh" "$root" "$ui" "$dispatch"
echo "D-Bus integration test passed"
