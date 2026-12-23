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
cc -Wl,-z,pack-relative-relocs "$root/main.c" -o "$root/lilt-ui"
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
