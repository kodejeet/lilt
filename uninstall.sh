#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"

LILT_PREFIX_EXPLICIT=0
LILT_PREFIX=""
LILT_BIN_DIR=""
LILT_DATA_DIR=""
LILT_CONFIG_DIR=""
LILT_SYSTEMD_DIR=""

usage() {
    cat <<'EOF'
Usage: ./uninstall.sh [OPTIONS]
  --prefix DIR       Uninstall from custom prefix (default: $HOME/.local)
  --bin-dir DIR      Override binary install directory
  --data-dir DIR     Override desktop-entry data directory
  --config-dir DIR   Override user config directory
  --systemd-dir DIR  Override systemd user unit directory
  -h, --help         Show this help
EOF
}

while (( $# > 0 )); do
    case "$1" in
        --prefix) LILT_PREFIX=$2; LILT_PREFIX_EXPLICIT=1; shift ;;
        --bin-dir) LILT_BIN_DIR=$2; shift ;;
        --data-dir) LILT_DATA_DIR=$2; shift ;;
        --config-dir) LILT_CONFIG_DIR=$2; shift ;;
        --systemd-dir) LILT_SYSTEMD_DIR=$2; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Usage: ./uninstall.sh [--prefix DIR]" >&2; exit 2 ;;
    esac
    shift
done

if (( EUID == 0 && ! LILT_PREFIX_EXPLICIT )); then
    echo "Run as your desktop user (or pass --prefix DIR for an explicit system prefix)." >&2
    exit 1
fi

export LILT_PREFIX_EXPLICIT LILT_PREFIX LILT_BIN_DIR LILT_DATA_DIR LILT_CONFIG_DIR LILT_SYSTEMD_DIR
source scripts/paths.sh
validate_paths
check_ownership

# Preflight both entries before deleting anything they may reference.
check_startup_files 1 1
if [[ -f $unit ]]; then
    check_unit_inactive
    rm -- "$unit"
fi
rm -f -- "$autostart_file"
rm -f -- "$binary" "$ui_binary" "$desktop"
printf 'Retained your settings at %s and history at %s. Remove any manual shortcut from your desktop settings.\n' "$settings" "$history_db"
