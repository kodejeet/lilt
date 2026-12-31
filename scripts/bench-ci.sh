#!/usr/bin/env bash
# Use the same default-feature release build as the CI test job.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
export LC_NUMERIC=C
if (( $# > 1 )) || [[ $# == 1 && ${1:-} != --no-display ]]; then
    echo "Usage: $0 [--no-display]" >&2
    exit 2
fi

cargo +stable build --locked --release --target-dir target --bins --example search
rustc +stable --version
printf 'arch=%s profile=release sqlite=bundled\n' "$(uname -m)"
dispatcher=$(stat -c %s target/release/lilt)
ui=$(stat -c %s target/release/lilt-ui)
printf 'dispatcher_bytes=%s ui_bytes=%s total_bytes=%s\n' "$dispatcher" "$ui" "$((dispatcher + ui))"

echo 'Search · 1,000 synthetic entries, top 7, nanoseconds'
target/release/examples/search

if [[ ${1:-} == --no-display ]]; then
    echo 'Skipped X11 activation, memory and idle CPU (--no-display).'
    exit 0
fi

echo 'X11 · private Xvfb, 100 presentations, 15 seconds idle'
SOAK_CYCLES=100 SOAK_IDLE_SECONDS=15 LILT_TEST_BIN="$PWD/target/release" \
    ./scripts/soak-x11.sh
