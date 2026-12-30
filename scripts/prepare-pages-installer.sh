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
sed -E \
    -e "s/^    local commit=[0-9a-f]{40}$/    local commit=$commit/" \
    -e "s/^    local digest=[0-9a-f]{64}$/    local digest=$digest/" \
    install.sh > site/install

# Fail the deployment if the source pin format ever changes.
grep -Fx "    local commit=$commit" site/install
grep -Fx "    local digest=$digest" site/install
bash -n site/install
