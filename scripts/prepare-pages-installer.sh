#!/usr/bin/env bash
# Run from the Pages checkout. Stamp the published copy only, never commit a
# checksum of an archive that includes that same checksum.
set -euo pipefail

commit=$(git rev-parse --verify HEAD)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
curl -fsSL --proto '=https' --tlsv1.2 --retry 3 \
    "https://github.com/kodejeet/lilt/archive/$commit.tar.gz" -o "$work/source.tar.gz"

# Compare the archive with the checked-out revision before trusting its digest.
mkdir "$work/expected" "$work/actual"
git archive HEAD | tar -xf - -C "$work/expected"
tar -xzf "$work/source.tar.gz" -C "$work/actual"
diff -qr --no-dereference "$work/expected" "$work/actual/lilt-$commit"

digest=$(sha256sum < "$work/source.tar.gz")
digest=${digest%% *}
# Deploy binaries and their immutable checksums in the same Pages snapshot.
# An old installer must fail closed if its corresponding build has expired.
dest="site/builds/$commit"
mkdir -p "$dest"
for target in {x86_64,aarch64}-{glibc,musl}; do
    file="target/downloads/$target.tar.gz"
    test -s "$file"
    hash=$(sha256sum < "$file")
    printf '# lilt-bundle %s %s %s\n' "$target" "${hash%% *}" "$(stat -c %s "$file")" >> "$work/pins"
    install -m 0644 "$file" "$dest/"
done

sed -e "s/^    local commit=UNSTAMPED$/    local commit=$commit/" \
    -e "s/^    local digest=UNSTAMPED$/    local digest=$digest/" \
    -e "/^# BUNDLE_PINS$/r $work/pins" -e '/^# BUNDLE_PINS$/d' \
    install.sh > site/install
grep -Fx "    local commit=$commit" site/install
grep -Fx "    local digest=$digest" site/install
[[ $(grep -c '^# lilt-bundle ' site/install) == 4 ]]
bash -n site/install
