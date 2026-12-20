#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source scripts/paths.sh
if (( EUID == 0 )); then echo "Run as your desktop user." >&2; exit 1; fi
if (( $# > 1 )) || [[ ${1:-} != "" && ${1:-} != --with-service ]]; then
    echo "Usage: ./install.sh [--with-service]" >&2
    exit 2
fi
[[ -x target/release/lilt ]] || { echo "Missing target/release/lilt" >&2; exit 1; }
[[ -x target/release/lilt-ui ]] || { echo "Missing target/release/lilt-ui" >&2; exit 1; }
# Quoted Exec supports spaces. Reject special field codes, escapes and
# control characters instead of generating an ambiguous desktop entry.
if [[ $binary =~ [[:cntrl:]] || $binary == *['"\$%`=']* ]]; then
    echo "Cannot safely encode this HOME path in a desktop entry." >&2
    exit 1
fi
check_ownership
if [[ ${1:-} == --with-service && -f $unit ]] && ! same_contents packaging/lilt.service "$unit"; then
    echo "Modified unit: $unit" >&2
    exit 1
fi

mkdir -p -- "$(dirname -- "$binary")" "$(dirname -- "$desktop")" "$(dirname -- "$settings")"
tmp=$(mktemp -- "$desktop.XXXXXX")
trap 'rm -f -- "$tmp"' EXIT
digest=$(sha256sum < target/release/lilt)
ui_digest=$(sha256sum < target/release/lilt-ui)
while IFS= read -r line; do
    if [[ $line == Exec=* ]]; then
        printf 'Exec="%s"\n' "$binary"
    else
        printf '%s\n' "$line"
    fi
done < packaging/local.lilt.Launcher.desktop > "$tmp"
printf 'X-Lilt-SHA256=%s\n' "${digest%% *}" >> "$tmp"
printf 'X-Lilt-UI-SHA256=%s\n' "${ui_digest%% *}" >> "$tmp"
chmod 0644 "$tmp"
install -m 0755 -- target/release/lilt "$binary"
install -m 0755 -- target/release/lilt-ui "$ui_binary"
mv -fT -- "$tmp" "$desktop"
if [[ ! -e $settings ]]; then install -m 0644 -- packaging/config "$settings"; fi
if [[ ${1:-} == --with-service ]]; then
    install -Dm 0644 -- packaging/lilt.service "$unit"
    echo "Installed the optional unit without enabling it."
fi
printf 'GNOME shortcut command: %s\n' "$binary"
