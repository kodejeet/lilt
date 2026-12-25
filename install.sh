#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"

with_service=0
with_autostart=0
check_only=0
dry_run=0
do_rollback=0
src_override=""
LILT_PREFIX_EXPLICIT=0
LILT_PREFIX=""
LILT_BIN_DIR=""
LILT_DATA_DIR=""
LILT_CONFIG_DIR=""
LILT_SYSTEMD_DIR=""

usage() {
    cat <<'EOF'
Usage: ./install.sh [OPTIONS]
  --with-service     Install the optional systemd user unit (never auto-enabled)
  --with-autostart   Install an optional XDG autostart resident entry (for non-systemd sessions)
  --prefix DIR       Install under custom prefix (default: $HOME/.local)
  --bin-dir DIR      Override binary install directory
  --data-dir DIR     Override desktop-entry data directory
  --config-dir DIR   Override user config directory
  --systemd-dir DIR  Override systemd user unit directory
  --source DIR       Install prebuilt lilt and lilt-ui from DIR
  --check            Inspect architecture, libc, distro hints, and runtime deps without writing
  --dry-run          Show planned actions without modifying any files
  --rollback         Restore the previous installation snapshot (preserves config and history)
  -h, --help         Show this help
EOF
}

while (( $# > 0 )); do
    case "$1" in
        --with-service) with_service=1 ;;
        --with-autostart) with_autostart=1 ;;
        --prefix) LILT_PREFIX=$2; LILT_PREFIX_EXPLICIT=1; shift ;;
        --bin-dir) LILT_BIN_DIR=$2; shift ;;
        --data-dir) LILT_DATA_DIR=$2; shift ;;
        --config-dir) LILT_CONFIG_DIR=$2; shift ;;
        --systemd-dir) LILT_SYSTEMD_DIR=$2; shift ;;
        --source) src_override=$2; shift ;;
        --check) check_only=1 ;;
        --dry-run) dry_run=1 ;;
        --rollback) do_rollback=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Usage: ./install.sh [--with-service] [--prefix DIR] [--source DIR] [--check] [--dry-run] [--rollback]" >&2; exit 2 ;;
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

if (( check_only )); then
    report_environment
    exit 0
fi

if (( do_rollback )); then
    check_package_owner
    restore_backup
    exit 0
fi

host_arch=$(detect_host_arch)
libc_info=$(detect_libc)
libc_impl=${libc_info%% *}
libc_ver=${libc_info#* }

select_source_dir() {
    if [[ -n $src_override ]]; then
        [[ -x "$src_override/lilt" && -x "$src_override/lilt-ui" ]] || {
            echo "Missing executable lilt/lilt-ui in $src_override" >&2
            exit 1
        }
        printf '%s\n' "$src_override"
        return
    fi
    local candidate
    for candidate in "$PWD/bin" "$PWD/target/release" "$PWD/target/portable"; do
        if [[ -x "$candidate/lilt" && -x "$candidate/lilt-ui" ]]; then
            if binary_compatible "$candidate/lilt" "$host_arch" "$libc_impl" "$libc_ver" &&
               binary_compatible "$candidate/lilt-ui" "$host_arch" "$libc_impl" "$libc_ver"; then
                printf '%s\n' "$candidate"
                return
            fi
        fi
    done
    # Emit a specific error if a build exists but is incompatible.
    for candidate in "$PWD/bin" "$PWD/target/release" "$PWD/target/portable"; do
        if [[ -x "$candidate/lilt" || -x "$candidate/lilt-ui" ]]; then
            echo "Found binaries in $candidate, but they are incompatible with $host_arch ($libc_impl $libc_ver)." >&2
            exit 1
        fi
    done
    echo "Missing target/release/lilt" >&2
    exit 1
}

src_dir=$(select_source_dir)
src_lilt="$src_dir/lilt"
src_ui="$src_dir/lilt-ui"

[[ -x $src_lilt ]] || { echo "Missing $src_lilt" >&2; exit 1; }
[[ -x $src_ui ]] || { echo "Missing $src_ui" >&2; exit 1; }
if ! binary_compatible "$src_lilt" "$host_arch" "$libc_impl" "$libc_ver" ||
   ! binary_compatible "$src_ui" "$host_arch" "$libc_impl" "$libc_ver"; then
    echo "Selected binaries in $src_dir are incompatible with $host_arch ($libc_impl $libc_ver)." >&2
    exit 1
fi

# Quoted Exec supports spaces. Reject special field codes, escapes and
# control characters instead of generating an ambiguous desktop entry.
if [[ $binary =~ [[:cntrl:]] || $binary == *['"\$%`=']* ]]; then
    echo "Cannot safely encode this binary path in a desktop entry." >&2
    exit 1
fi

check_ownership
if (( with_service )) && [[ -f $unit ]]; then
    unit_check=$(mktemp)
    render_unit packaging/lilt.service "$unit_check"
    if ! same_contents "$unit_check" "$unit"; then
        rm -f -- "$unit_check"
        echo "Modified unit: $unit" >&2
        exit 1
    fi
    rm -f -- "$unit_check"
fi
if (( with_autostart )) && [[ -f $autostart_file ]]; then
    auto_check=$(mktemp)
    render_autostart packaging/autostart/local.lilt.Launcher.desktop "$auto_check"
    if ! same_contents "$auto_check" "$autostart_file"; then
        rm -f -- "$auto_check"
        echo "Modified autostart entry: $autostart_file" >&2
        exit 1
    fi
    rm -f -- "$auto_check"
fi

if (( dry_run )); then
    report_environment
    printf 'Source binaries: %s\n' "$src_dir"
    printf 'Would install:   %s, %s, %s\n' "$binary" "$ui_binary" "$desktop"
    (( with_service )) && printf 'Would install:   %s\n' "$unit"
    (( with_autostart )) && printf 'Would install:   %s\n' "$autostart_file"
    [[ -e $settings ]] && printf 'Would preserve:  %s\n' "$settings" || printf 'Would create:    %s\n' "$settings"
    printf 'Would preserve:  %s\n' "$history_db"
    exit 0
fi

# Warn about missing optional/required runtime deps without installing anything.
if ! has_libxkbcommon; then
    family=$(detect_distro_family)
    printf 'Warning: libxkbcommon.so.0 not found. Hint: %s\n' "$(hint_for_family "$family")" >&2
fi

if [[ -f $binary || -f $ui_binary || -f $desktop || ( $with_service -eq 1 && -f $unit ) || ( $with_autostart -eq 1 && -f $autostart_file ) ]]; then
    save_backup "$with_service" "$with_autostart"
    rollback_ready=1
else
    rollback_ready=0
fi

mkdir -p -- "$(dirname -- "$binary")" "$(dirname -- "$desktop")" "$(dirname -- "$settings")"
tmp_desktop=$(mktemp -- "$desktop.XXXXXX")
tmp_lilt=$(mktemp -- "$binary.XXXXXX")
tmp_ui=$(mktemp -- "$ui_binary.XXXXXX")
tmp_unit=""
tmp_autostart=""
cleanup_tmp() {
    rm -f -- "$tmp_desktop" "$tmp_lilt" "$tmp_ui" ${tmp_unit:+"$tmp_unit"} ${tmp_autostart:+"$tmp_autostart"}
}
on_err() {
    cleanup_tmp
    if (( rollback_ready )); then
        echo "Install failed; rolling back previous installation." >&2
        restore_backup || true
    fi
}
trap on_err ERR
trap cleanup_tmp EXIT

digest=$(sha256sum < "$src_lilt")
ui_digest=$(sha256sum < "$src_ui")
while IFS= read -r line; do
    if [[ $line == Exec=* ]]; then
        printf 'Exec="%s"\n' "$binary"
    else
        printf '%s\n' "$line"
    fi
done < packaging/local.lilt.Launcher.desktop > "$tmp_desktop"
printf 'X-Lilt-SHA256=%s\n' "${digest%% *}" >> "$tmp_desktop"
printf 'X-Lilt-UI-SHA256=%s\n' "${ui_digest%% *}" >> "$tmp_desktop"
chmod 0644 "$tmp_desktop"

install -m 0755 -- "$src_lilt" "$tmp_lilt"
install -m 0755 -- "$src_ui" "$tmp_ui"
mv -fT -- "$tmp_lilt" "$binary"
mv -fT -- "$tmp_ui" "$ui_binary"
mv -fT -- "$tmp_desktop" "$desktop"
if [[ ! -e $settings ]]; then
    install -m 0644 -- packaging/config "$settings"
fi
if (( with_service )); then
    mkdir -p -- "$(dirname -- "$unit")"
    tmp_unit=$(mktemp -- "$unit.XXXXXX")
    render_unit packaging/lilt.service "$tmp_unit"
    chmod 0644 "$tmp_unit"
    mv -fT -- "$tmp_unit" "$unit"
    svc=$(detect_service_manager)
    if [[ $svc == none || $svc == openrc || $svc == runit || $svc == s6 ]]; then
        echo "Installed systemd unit file; active service manager is $svc (consider --with-autostart or packaging/init/README.md)."
    else
        echo "Installed the optional unit without enabling it."
    fi
fi
if (( with_autostart )); then
    mkdir -p -- "$(dirname -- "$autostart_file")"
    tmp_autostart=$(mktemp -- "$autostart_file.XXXXXX")
    render_autostart packaging/autostart/local.lilt.Launcher.desktop "$tmp_autostart"
    chmod 0644 "$tmp_autostart"
    mv -fT -- "$tmp_autostart" "$autostart_file"
    echo "Installed optional XDG autostart entry at $autostart_file."
fi
printf 'Shortcut command: %s\n' "$binary"
