#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

backend=${1:-stable}
if [ "$#" -gt 0 ]; then shift; fi
if [ "${MOLD:-0}" = 1 ]; then
    # Ubuntu packages can be extracted locally for a per-project comparison.
    if ! command -v mold >/dev/null && [ -x target/tools/mold/usr/bin/mold ]; then
        tools="$PWD/target/tools/mold/usr"
        export PATH="$tools/bin:$PATH"
        export LD_LIBRARY_PATH="$tools/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    fi
    command -v mold >/dev/null || { echo "mold is missing" >&2; exit 1; }
    set -- --config .cargo/mold.toml "$@"
fi
set -- --locked "$@"
case "$backend" in
    stable) exec cargo +stable build "$@" ;;
    cranelift)
        export CARGO_PROFILE_DEV_CODEGEN_BACKEND=cranelift
        export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/cranelift}"
        exec cargo +nightly build -Zcodegen-backend "$@" ;;
    *) echo "Usage: $0 [stable|cranelift] [cargo build options...]" >&2; exit 2 ;;
esac
