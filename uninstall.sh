#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source scripts/paths.sh
if (( EUID == 0 )); then echo "Run as your desktop user." >&2; exit 1; fi
check_ownership
if [[ -f $unit ]] && same_contents packaging/lilt.service "$unit"; then
    if systemctl --user is-active --quiet lilt.service ||
       systemctl --user is-enabled --quiet lilt.service ||
       [[ -L $config/systemd/user/graphical-session.target.wants/lilt.service ]]; then
        echo "First run: systemctl --user disable --now lilt.service" >&2
        exit 1
    fi
    rm -- "$unit"
elif [[ -f $unit ]]; then
    echo "Keeping modified unit: $unit" >&2
fi
rm -f -- "$binary" "$ui_binary" "$desktop"
printf 'Retained your settings at %s. Remove the shortcut in GNOME Settings.\n' "$settings"
