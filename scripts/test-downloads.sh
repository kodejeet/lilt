#!/usr/bin/env bash
# Exercise an unpublished Pages build. Only transport is replaced.
set -euo pipefail
script=$(realpath "$1")
export BUILDS
BUILDS=$(realpath "$2")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
export HOME="$work/home" TMPDIR="$work/tmp" PATH="$work/bin:/usr/bin:/bin"
unset XDG_DATA_HOME XDG_STATE_HOME XDG_CONFIG_HOME LILT_HISTORY
mkdir "$HOME" "$TMPDIR" bin
cat > bin/curl <<'CURL'
#!/usr/bin/env bash
set -eu
url=${!#}
case "$url" in
    "https://kodejeet.github.io/lilt/builds/${BUILDS##*/}/"*.tar.gz)
        cp "$BUILDS/${url##*/}" bundle.tar.gz ;;
    *) echo "Unexpected download $url" >&2; exit 1 ;;
esac
CURL
printf '#!/bin/sh\necho "unexpected compilation" >&2\nexit 1\n' > bin/cargo
chmod +x bin/*
bash -s -- --dry-run < "$script" > preview
test ! -e "$HOME/.local"
bash "$script" > result
cat result
grep -F 'Download (' result
grep -F 'Install size' preview | grep -Ff - result
test "$(find "$HOME/.local/share/icons" -name '*.png' | wc -l)" -eq 8
installed=$(find "$HOME" -type f -printf '%s\n' | awk '{n+=$1} END {print n}')
grep -F "($installed bytes)" result
"$HOME/.local/bin/lilt" --version
"$HOME/.local/bin/lilt-ui" --version
"$HOME/.local/bin/lilt" --uninstall --purge
test ! -e "$HOME/.local/bin/lilt"
test -z "$(find "$TMPDIR" -mindepth 1 -print -quit)"
