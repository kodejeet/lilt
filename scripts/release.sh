#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

dest=target/release
unset LILT_PORTABLE
if [ "$#" -eq 1 ] && [ "$1" = --portable ]; then
    export LILT_PORTABLE=1
    dest=target/portable
elif [ "$#" -ne 0 ]; then
    echo "Usage: ./scripts/release.sh [--portable]" >&2
    exit 2
fi

# Production release builds use nightly Rust's build-std so panic
# immediate-abort removes unwinding metadata, backtrace symbolization and
# location/debug formatting from both binaries. The stable toolchain remains
# sufficient for development, tests and the probe builds.
if ! rustc +nightly --print sysroot >/dev/null 2>&1; then
    echo "Release builds require the nightly Rust toolchain." >&2
    echo "Install it with: rustup toolchain install nightly --component rust-src" >&2
    exit 1
fi
sysroot=$(rustc +nightly --print sysroot)
if [ ! -d "$sysroot/lib/rustlib/src/rust/library" ]; then
    echo "Release builds require the nightly rust-src component." >&2
    echo "Install it with: rustup component add rust-src --toolchain nightly" >&2
    exit 1
fi
target=$(rustc +nightly -vV | sed -n 's/^host: //p')
if [ "$target" != x86_64-unknown-linux-gnu ]; then
    echo "Size-optimized release builds currently support x86_64-unknown-linux-gnu only." >&2
    exit 1
fi

# Keep tiny-skia and ttf-parser at their speed-optimized levels in Cargo.toml;
# only panic diagnostics, unwind tables and dead formatting are removed here.
# The bundled rust-lld performs section GC and identical-code folding without
# requiring a distribution lld or mold package.
export RUSTFLAGS='-Zunstable-options -Cpanic=immediate-abort -Cforce-unwind-tables=no -Zlocation-detail=none -Zfmt-debug=none -Clinker-features=+lld -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--icf=all'

cargo +nightly build --locked --release --target "$target" \
    -Zbuild-std=std,panic_abort \
    -Zbuild-std-features=optimize_for_size \
    --bins

# Keep the local install intact if the portable ABI check fails.
out="target/$target/release"
if [ -n "${LILT_PORTABLE:-}" ]; then
    ./scripts/check-portable.sh "$out"
fi
mkdir -p "$dest"
rm -f "$dest/lilt" "$dest/lilt-ui"
cp "$out/lilt" "$out/lilt-ui" "$dest/"
