#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

# Production always uses the stable release profile, without instrumentation.
exec cargo +stable build --locked --release --bin lilt
