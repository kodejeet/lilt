#!/usr/bin/env bash
# Run a long open/filter/launch/dismiss lifecycle in a private headless Mutter
# session while checking RSS, PSS, file descriptor and memfd stability.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

cycles=${SOAK_CYCLES:-600}
if ! [[ $cycles =~ ^[0-9]+$ ]] || (( cycles < 500 || cycles > 1000 )); then
    echo "SOAK_CYCLES must be an integer from 500 to 1000" >&2
    exit 2
fi
for tool in dbus-run-session mutter timeout cargo; do
    command -v "$tool" >/dev/null || {
        echo "soak test requires $tool" >&2
        exit 2
    }
done

root=$(mktemp -d)
pid=
cleanup() {
    if [[ -n $pid ]] && kill -0 "$pid" 2>/dev/null; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -p "$root/run" "$root/config" "$root/applications" "$root/empty"
chmod 700 "$root/run"
for name in Editor Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/true\n' \
        "$name" > "$root/applications/$name.desktop"
done
ln -s /bin/true "$root/gio"

# Build the release test harness once before starting the private session.
CARGO_NET_OFFLINE=true cargo +stable test --locked --release --bin lilt-ui --no-run

cat > "$root/session.sh" <<'INNER'
set -eu
root=$1
cycles=$2
export XDG_RUNTIME_DIR="$root/run"
mutter --headless --wayland --virtual-monitor 1920x1080 --no-x11 \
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
env \
    WAYLAND_DISPLAY=wayland-0 \
    XDG_RUNTIME_DIR="$root/run" \
    XDG_CONFIG_HOME="$root/config" \
    XDG_DATA_HOME="$root" \
    XDG_DATA_DIRS="$root/empty" \
    XDG_CURRENT_DESKTOP=GNOME \
    LC_ALL=C \
    MALLOC_ARENA_MAX=2 \
    LILT_SOAK_FIXTURE="$root" \
    LILT_SOAK_CYCLES="$cycles" \
    LILT_HISTORY="$root/history.sqlite3" \
    timeout 180s cargo +stable test --locked --release --bin lilt-ui \
        ui::tests::wayland_lifecycle_soak -- --exact --ignored --nocapture --test-threads=1
INNER

/usr/bin/dbus-run-session -- bash "$root/session.sh" "$root" "$cycles"
echo "Lifecycle soak passed: $cycles open/filter/launch/dismiss cycles"
