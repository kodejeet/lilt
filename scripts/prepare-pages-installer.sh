#!/usr/bin/env bash
# Run from the Pages checkout. Stamp the published copy only, never commit a
# checksum of an archive that includes that same checksum.
set -euo pipefail

commit=$(git rev-parse --verify HEAD)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
curl -qfsSL --proto-redir '=https' --proto '=https' --tlsv1.2 --retry 3 \
    "https://github.com/kodejeet/lilt/archive/$commit.tar.gz" -o "$work/source.tar.gz"

# Compare the archive with the checked-out revision before trusting its digest.
mkdir "$work/expected" "$work/actual"
git archive HEAD | tar -xf - -C "$work/expected"
tar -xzf "$work/source.tar.gz" -C "$work/actual"
diff -qr --no-dereference "$work/expected" "$work/actual/lilt-$commit"

digest=$(sha256sum < "$work/source.tar.gz")
digest=${digest%% *}

source packaging/metadata.sh
version=$(lilt_version_from_cargo Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
assets=target/release-assets
mkdir -p "$assets"
./scripts/package.sh --source-tar --out "$work"
cp "$work/lilt-$version.tar.gz" "$work/PKGBUILD" "$assets/"
source_hash=$(sha256sum < "$assets/lilt-$version.tar.gz")
source_hash=${source_hash%% *}
grep -Fq "$source_hash" "$assets/PKGBUILD"

# Retain the old per-commit URLs for pre-beta dispatchers.
dest="site/builds/$commit"
mkdir -p "$dest"
for target in {x86_64,aarch64}-{glibc,musl}; do
    file="target/downloads/$target.tar.gz"
    test -s "$file"
    hash=$(sha256sum < "$file")
    printf '# lilt-bundle %s %s %s\n' "$target" "${hash%% *}" "$(stat -c %s "$file")" >> "$work/pins"
    install -m 0644 "$file" "$dest/"
    cp "$file" "$assets/lilt-$version-linux-$target.tar.gz"
done

{
    echo '# Lilt update format 1'
    echo "# lilt-release v$version $commit $source_hash"
    cat "$work/pins"
} > site/latest
sed -e "s/^    local commit=UNSTAMPED$/    local commit=$commit/" \
    -e "s/^    local digest=UNSTAMPED$/    local digest=$digest/" \
    -e "s/^    local release=UNSTAMPED$/    local release=v$version/" \
    -e "s/^    local source_hash=UNSTAMPED$/    local source_hash=$source_hash/" \
    -e "/^# BUNDLE_PINS$/r $work/pins" -e '/^# BUNDLE_PINS$/d' \
    install.sh > site/install
grep -Fx "    local commit=$commit" site/install
grep -Fx "    local digest=$digest" site/install
[[ $(grep -c '^# lilt-bundle ' site/install) == 4 ]]
bash -n site/install
grep -Fx "    local release=v$version" site/install
grep -Fx "    local source_hash=$source_hash" site/install
cp site/install "$assets/install.sh"
