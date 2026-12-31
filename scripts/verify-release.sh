#!/usr/bin/env bash
# Verify the package set and every release pin before publishing.
set -euo pipefail
source packaging/metadata.sh
version=$(lilt_version_from_cargo Cargo.toml)
stage=$(realpath "${1:-.}")
assets="$stage/target/release-assets"
site="$stage/site"
commit=$(git rev-parse HEAD)
cd "$assets"
sha256sum --strict -c SHA256SUMS
test "$(wc -l < SHA256SUMS)" = 12
test "$(find . -type f | wc -l)" = 13
test -s PKGBUILD
cmp install.sh "$site/install"
shopt -s nullglob
debs=(*.deb)
rpms=(*.rpm)
arch=(*.pkg.tar.zst)
(( ${#debs[@]} == 2 && ${#rpms[@]} == 2 && ${#arch[@]} == 1 ))
source_hash=$(sha256sum < "lilt-$version.tar.gz")
grep -Fx "# lilt-release v$version $commit ${source_hash%% *}" "$site/latest"
for target in {x86_64,aarch64}-{glibc,musl}; do
    archive="lilt-$version-linux-$target.tar.gz"
    cmp "$archive" "$site/builds/$commit/$target.tar.gz"
    hash=$(sha256sum < "$archive")
    pin="# lilt-bundle $target ${hash%% *} $(stat -c %s "$archive")"
    grep -Fx "$pin" "$site/latest"
    grep -Fxq "$pin" install.sh
done
