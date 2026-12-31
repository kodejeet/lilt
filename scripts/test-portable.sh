#!/bin/sh
# Verify the guard on real ELF inputs without needing an old root filesystem.
set -eu
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
cat > "$root/main.c" <<'EOF'
int main(void) { return 0; }
EOF
cc -Wl,-z,nopack-relative-relocs "$root/main.c" -o "$root/lilt"
cp "$root/lilt" "$root/lilt-ui"
./scripts/check-portable.sh "$root"
# GNU ld ignores -z pack-relative-relocs on AArch64. Use LLD to build
# the negative fixture and prove it actually contains packed relocations.
if [ "$(uname -m)" = aarch64 ]; then
    cc -fuse-ld=lld -fPIE -pie -Wl,--pack-dyn-relocs=relr "$root/main.c" -o "$root/packed"
else
    cc -fPIE -pie -Wl,-z,pack-relative-relocs "$root/main.c" -o "$root/packed"
fi
readelf -dW "$root/packed" | grep -q '(RELR)' || {
    echo "Linker did not produce a DT_RELR test fixture" >&2
    exit 1
}
cp "$root/packed" "$root/lilt-ui"
if ./scripts/check-portable.sh "$root" > "$root/result" 2>&1; then
    echo "accepted packed relative relocations" >&2
    exit 1
fi
grep -q 'packed relocations' "$root/result"
# Build a shared library providing a deliberately too-new versioned symbol.
echo 'void newer(void) {}' > "$root/new.c"
echo 'GLIBC_2.35 { global: newer; };' > "$root/new.map"
cc -shared -fPIC -Wl,--version-script="$root/new.map" "$root/new.c" -o "$root/libnew.so"
echo 'void newer(void); int main(void) { newer(); }' > "$root/main.c"
cc -Wl,-z,nopack-relative-relocs "$root/main.c" -L"$root" -lnew -o "$root/lilt-ui"
if ./scripts/check-portable.sh "$root" > "$root/result" 2>&1; then
    echo "accepted GLIBC_2.35" >&2
    exit 1
fi
grep -q 'requires GLIBC_2.35' "$root/result"

# Installer guard uses the detected host ABI rather than a fixed portable
# baseline. Exercise it separately on these same ELF fixtures.
bash -eu -o pipefail -s -- "$root" <<'BASH'
source scripts/paths.sh
root=$1
arch=$(detect_host_arch)
reject() {
    if "$@" >"$root/rejection" 2>&1; then
        echo "Unexpected success: $*" >&2
        exit 1
    fi
}
binary_compatible "$root/lilt" "$arch" glibc 2.34
reject binary_compatible "$root/lilt-ui" "$arch" glibc 2.34
grep -q GLIBC_2.35 "$root/rejection"
other=aarch64
[[ $arch != aarch64 ]] || other=x86_64
reject binary_compatible "$root/lilt" "$other" glibc 2.45
reject binary_compatible "$root/lilt" "$arch" musl 1.2
reject binary_compatible "$root/lilt" "$arch" glibc unknown
reject binary_compatible "$root/main.c" "$arch" glibc 2.45
for bad in 2 2.34.rc 2.34.1.0 2.34x '' unknown; do
    reject version_le "$bad" 2.34
    reject version_le 2.34 "$bad"
done
reject version_le 2.34.1 2.34
version_le 2.9 2.10
reject binary_compatible "$root/packed" "$arch" glibc 2.45
grep -q DT_RELR "$root/rejection"
mkdir "$root/empty"
PATH="$root/empty" reject binary_compatible "$root/lilt" "$arch" glibc 2.45
grep -q 'readelf required' "$root/rejection"
readelf() { echo "unparseable"; }
reject binary_compatible "$root/lilt" "$arch" glibc 2.45
readelf() { command readelf "$@"; return 1; }
reject binary_compatible "$root/lilt" "$arch" glibc 2.45
# Match Alpine ARM64 frame registration, while rejecting mixed libc builds.
readelf() {
    printf '%s\n' 'Class: ELF64 little endian' 'Type: DYN' 'Machine: AArch64' \
        '[Requesting program interpreter: /lib/ld-musl-aarch64.so.1]' \
        '(NEEDED) Shared library: [libc.musl-aarch64.so.1]' \
        '(NEEDED) Shared library: [libgcc_s.so.1]' \
        "File: $provider_fixture  Cnt: 1" "Name: $version_fixture  Flags: none"
}
provider_fixture=libgcc_s.so.1
version_fixture=GLIBC_2.0
binary_compatible "$root/lilt" aarch64 musl 1.2.6
provider_fixture=libc.so.6
reject binary_compatible "$root/lilt" aarch64 musl 1.2.6
provider_fixture=libgcc_s.so.1
version_fixture=GLIBC_2.34
reject binary_compatible "$root/lilt" aarch64 musl 1.2.6
echo "Installer ELF rejection checks passed"

# Exercise host detection without relying on the test runner's distribution.
getconf() { echo 'glibc 2.44'; }
[[ $(PATH="$root/empty" detect_libc) == 'glibc 2.44' ]]
getconf() { return 1; }
ldd() { echo 'ldd (GNU libc) 2.44'; }
[[ $(detect_libc) == 'glibc 2.44' ]]
ldd() { echo 'ldd (Ubuntu GLIBC 2.43-2ubuntu2.8) 2.43'; }
[[ $(detect_libc) == 'glibc 2.43' ]]
ldd() { printf 'musl libc (x86_64)\nVersion 1.2.6\n' >&2; return 1; }
[[ $(detect_libc) == 'musl 1.2.6' ]]
ldd() { echo 'BusyBox v1.37.0'; return 1; }
[[ $(detect_libc) != glibc* ]]

ldconfig() {
    printf '\tlibxkbcommon.so.0 (libc6) => /custom/lib/libxkbcommon.so.0\n'
    # Leave more than a pipe buffer after the match.
    printf '%1048576s\n' ''
}
xkbcommon_in_cache
ldconfig() { echo '  libxkbcommon.so.01 (libc6) => /custom/lib/libxkbcommon.so.01'; }
reject xkbcommon_in_cache
ldconfig() { echo '  libxkbcommon.so.0 (libc6) => /custom/lib/libxkbcommon.so.0'; return 1; }
reject xkbcommon_in_cache
echo "Installer libc and library cache checks passed"
BASH
