#!/usr/bin/env bash
# Exercise both roles on a headless Sway display. Input goes exclusively to
# the test compositor. The only application it can launch writes a marker.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
for tool in dbus-run-session sway wtype gio gdbus timeout; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 2; }
done
bin=${LILT_TEST_BIN:-$PWD/target/release}
[[ -x $bin/lilt && -x $bin/lilt-ui ]] || { echo "Run ./scripts/release.sh first" >&2; exit 2; }
if [[ -z ${LILT_PROBE_DIR:-} ]]; then
    cargo +stable build --locked --release --features probe --target-dir target/probe --bins
    LILT_PROBE_DIR="$PWD/target/probe/release"
fi
export LILT_PROBE_DIR

root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
mkdir -p "$root"/{run,config,cache,data/applications,empty}
chmod 700 "$root/run"
printf '%s\n' 'xwayland disable' 'output * mode 1280x800' > "$root/sway.conf"
for name in Editor Files Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/sh "%s/record" %s\n' \
        "$name" "$root" "$name" > "$root/data/applications/$name.desktop"
done
echo 'echo "$1" >> "$HOME/launched"' > "$root/record"

unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET SWAYSOCK I3SOCK XDG_ACTIVATION_TOKEN LILT_WAYLAND_SHELL
export HOME="$root" XDG_RUNTIME_DIR="$root/run" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state"
export LILT_HISTORY="$root/history"
export XDG_CURRENT_DESKTOP=sway XDG_SESSION_TYPE=wayland
export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman
dbus-run-session -- bash -eu -o pipefail -s -- "$bin" <<'SESSION'
bin=$1
sway -c "$HOME/sway.conf" >"$HOME/sway.log" 2>&1 &
wm=$!
ui=
cleanup() {
    if [[ -n $ui ]]; then kill "$ui" 2>/dev/null || true; fi
    kill "$wm" 2>/dev/null || true
    wait || true
}
trap cleanup EXIT
wait_for() {
    for _ in {1..150}; do
        if "$@"; then return; fi
        sleep .03
    done
    echo "Timed out waiting for $*" >&2
    tail -20 "$HOME/sway.log" >&2
    exit 1
}
find_display() {
    local socket
    for socket in "$XDG_RUNTIME_DIR"/wayland-*; do
        if [[ -S $socket ]]; then
            export WAYLAND_DISPLAY=${socket##*/}
            return 0
        fi
    done
    return 1
}
wait_for find_display
export XDG_DATA_DIRS="$HOME/empty"
if LILT_WAYLAND_SHELL=invalid timeout 5 "$bin/lilt-ui" 2>"$HOME/invalid"; then
    echo 'Accepted invalid shell selection' >&2
    exit 1
fi
grep -q 'LILT_WAYLAND_SHELL must be' "$HOME/invalid"
for role in auto layer xdg; do
    LILT_TIMING=1 LILT_WAYLAND_SHELL=$role timeout 5 "$LILT_PROBE_DIR/lilt-ui" \
        >"$HOME/frame" 2>"$HOME/timing" || { cat "$HOME/timing" >&2; exit 1; }
    grep -q '^frame ' "$HOME/frame"
    if [[ $role == xdg ]]; then
        grep -q '^timing configure serial=' "$HOME/timing"
    else
        grep -q '^timing layer configure serial=' "$HOME/timing"
    fi
done

"$bin/lilt-ui" --resident &
ui=$!
ready() {
    gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
        -m org.freedesktop.DBus.NameHasOwner local.lilt.Launcher | grep -q true
}
visible() { grep -q 'memfd:smithay' "/proc/$ui/maps"; }
hidden() { kill -0 "$ui" && ! visible; }
wait_for ready
for key in Escape Return; do
    timeout 5 "$bin/lilt"
    wait_for visible
    # Keep one virtual keyboard through dismissal. Removing the only
    # keyboard between typing and Enter makes Sway send a focus leave.
    timeout 5 "$bin/lilt"
    timeout 5 wtype -s 100 term -s 100 -k "$key"
    wait_for hidden
    if [[ $key == Escape ]]; then [[ ! -e $HOME/launched ]]; fi
done
wait_for test -s "$HOME/launched"
[[ $(cat "$HOME/launched") == Terminal ]]
echo 'Layer Shell passed on Sway (automatic and forced roles, filtering, repeated activation, Escape, reopen and launch)'
SESSION
