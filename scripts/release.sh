#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

dest=target/release
target=""
unset LILT_PORTABLE

while [ "$#" -gt 0 ]; do
    case "$1" in
        --portable)
            export LILT_PORTABLE=1
            dest=target/portable
            ;;
        --target)
            shift
            [ "$#" -gt 0 ] || { echo "Missing argument for --target" >&2; exit 2; }
            target=$1
            ;;
        -h|--help)
            echo "Usage: ./scripts/release.sh [--portable] [--target <rust-triple>]"
            exit 0
            ;;
        *)
            echo "Usage: ./scripts/release.sh [--portable] [--target <rust-triple>]" >&2
            exit 2
            ;;
    esac
    shift
done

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
if [ -z "$target" ]; then
    target=$(rustc +nightly -vV | sed -n 's/^host: //p')
fi
case "$target" in
    x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu|x86_64-unknown-linux-musl|aarch64-unknown-linux-musl) ;;
    *)
        echo "Unsupported release target: $target" >&2
        exit 1
        ;;
esac

# Keep tiny-skia and ttf-parser at their speed-optimized levels in Cargo.toml;
# only panic diagnostics, unwind tables and dead formatting are removed here.
base_flags='-Zunstable-options -Cpanic=immediate-abort -Cforce-unwind-tables=no -Zlocation-detail=none -Zfmt-debug=none -Clinker-features=+lld -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--icf=all'
case "$target" in
    *-musl)
        # Link libxkbcommon.so.0 dynamically on Alpine/Void musl systems rather
        # than requiring a static libxkbcommon.a archive.
        export RUSTFLAGS="$base_flags -Ctarget-feature=-crt-static"
        ;;
    *)
        export RUSTFLAGS="$base_flags"
        ;;
esac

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
