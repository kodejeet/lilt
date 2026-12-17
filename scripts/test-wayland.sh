#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
: "${WAYLAND_DISPLAY:?Run in a Wayland session}"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
mkdir "$root/applications"
fixture() {
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/usr/bin/true\nIcon=utilities-terminal\n' "$2" \
        > "$root/applications/local.lilt.$1.desktop"
}
fixture SmokeTest LiltFixtureOne
fixture SmokeTestTwo LiltFixtureTwo
# Compile before starting the timeout. Keep only the test process under it.
cargo +stable test --locked --bin lilt-ui --no-run
XDG_DATA_HOME="$root" timeout 20s cargo +stable test --locked --bin lilt-ui \
    ui::tests::wayland_launch -- --exact --ignored --test-threads=1
