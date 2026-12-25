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

if [[ -f $unit ]]; then
    unit_check=$(mktemp)
    render_unit packaging/lilt.service "$unit_check"
    if same_contents "$unit_check" "$unit"; then
        rm -f -- "$unit_check"
        if command -v systemctl >/dev/null 2>&1 &&
           { systemctl --user is-active --quiet lilt.service ||
             systemctl --user is-enabled --quiet lilt.service; }; then
            echo "First run: systemctl --user disable --now lilt.service" >&2
            exit 1
        fi
        if [[ -L $config/systemd/user/graphical-session.target.wants/lilt.service ]]; then
            echo "First run: systemctl --user disable --now lilt.service" >&2
            exit 1
        fi
        rm -- "$unit"
    else
        rm -f -- "$unit_check"
        echo "Keeping modified unit: $unit" >&2
    fi
fi
if [[ -f $autostart_file ]]; then
    auto_check=$(mktemp)
    render_autostart packaging/autostart/local.lilt.Launcher.desktop "$auto_check"
    if same_contents "$auto_check" "$autostart_file"; then
        rm -f -- "$auto_check" "$autostart_file"
    else
        rm -f -- "$auto_check"
        echo "Keeping modified autostart entry: $autostart_file" >&2
    fi
fi
rm -f -- "$binary" "$ui_binary" "$desktop"
printf 'Retained your settings at %s and history at %s. Remove any manual shortcut from your desktop settings.\n' "$settings" "$history_db"
