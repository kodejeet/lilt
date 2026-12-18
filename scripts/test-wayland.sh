#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

: "${WAYLAND_DISPLAY:?Run in a Wayland session}"

# Build the instrumented launcher in its own target directory. Probe binaries
# use a private application ID, never launch applications, and hide after the
# first frame callback so the test works without keyboard fixtures.
CARGO_NET_OFFLINE=true cargo +stable build --locked --release \
    --features probe --target-dir target/probe --bins
ui=target/probe/release/lilt-ui
dispatch=target/probe/release/lilt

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

# The group keeps concurrent test runs on separate D-Bus names.
export LILT_PROBE_GROUP=$$

wait_for() {
    local file=$1 pattern=$2 count=${3:-1}
    for _ in $(seq 1 200); do
        if [[ $(grep -c -- "$pattern" "$file" 2>/dev/null || true) -ge $count ]]; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

fail() {
    echo "Wayland test failed: $1" >&2
    [[ -f $root/resident.err ]] && sed -n '1,80p' "$root/resident.err" >&2
    exit 1
}

"$ui" --resident >"$root/resident.out" 2>"$root/resident.err" &
pid=$!
wait_for "$root/resident.out" '^ready$' || fail "resident never became ready"
kill -0 "$pid" 2>/dev/null || fail "resident exited before activation"

# First presentation covers one-shot initialization in the resident. The
# second proves a warm resident creates and maps a fresh surface after hiding.
for cycle in 1 2; do
    timeout 5s "$dispatch" || fail "activation $cycle failed"
    wait_for "$root/resident.out" '^frame ' "$cycle" ||
        fail "activation $cycle produced no frame"
    kill -0 "$pid" 2>/dev/null || fail "resident exited after activation $cycle"
    if grep -q 'memfd:' "/proc/$pid/maps"; then
        fail "shared-memory buffer remained mapped after activation $cycle"
    fi
done

kill "$pid"
wait "$pid" 2>/dev/null || true
pid=

# A normal invocation still works without a resident and exits on its frame.
timeout 10s "$ui" >"$root/one-shot.out" 2>"$root/one-shot.err" ||
    fail "one-shot presentation failed"
grep -q '^frame ' "$root/one-shot.out" || fail "one-shot produced no frame"

echo "Wayland test passed: resident activations 2, one-shot 1"
