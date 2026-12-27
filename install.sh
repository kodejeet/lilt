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

if (( do_rollback && (check_only || with_service || with_autostart) )) || { (( do_rollback )) && [[ -n $src_override ]]; }; then
    echo "--rollback accepts only destination overrides and --dry-run" >&2
    exit 2
fi
if (( check_only )); then
    report_environment
    [[ -n $src_override ]] || exit 0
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

# Quoted Exec supports spaces. Reject special field codes, escapes and
# control characters instead of generating an ambiguous desktop entry.
if [[ $binary =~ [[:cntrl:]] || $binary == *['"\$%`=']* ]]; then
    echo "Cannot safely encode this binary path in a desktop entry." >&2
    exit 1
fi

# All paths come from validated command-line options, never from a manifest.
declare -A paths=([binary]="$binary" [ui_binary]="$ui_binary" [desktop]="$desktop"
    [unit]="$unit" [autostart]="$autostart_file" [settings]="$settings")
keys=(binary ui_binary desktop)

# Bind the last upgrade snapshot to this prefix, its optional startup files
# and their contents. A missing file must not be interpreted as a deletion.
manifest() {
    local dir=$1 key digest
    printf 'unit=%s\nautostart=%s\n' "$with_service" "$with_autostart"
    for key in "${keys[@]}"; do
        digest=absent
        if [[ -e $dir/$key ]]; then
            digest=$(sha256sum < "$dir/$key") || return 1
        fi
        printf '%s\t%s\t%s\n' "$key" "${paths[$key]}" "${digest%% *}"
    done
}

if (( do_rollback )); then
    if [[ ! -f $backup_dir/manifest || -L $backup_dir || -L $backup_dir/manifest ]]; then
        echo "No safe installation backup found at $backup_dir" >&2
        exit 1
    fi
    grep -qx 'unit=1' "$backup_dir/manifest" && with_service=1
    grep -qx 'autostart=1' "$backup_dir/manifest" && with_autostart=1
else
    src_dir=$(select_source_dir)
    src_lilt="$src_dir/lilt"
    src_ui="$src_dir/lilt-ui"

    # Automatic selection already verified both files.
    if [[ -n $src_override ]] && {
        ! binary_compatible "$src_lilt" "$host_arch" "$libc_impl" "$libc_ver" ||
        ! binary_compatible "$src_ui" "$host_arch" "$libc_impl" "$libc_ver"
    }; then
        echo "Selected binaries in $src_dir are incompatible with $host_arch ($libc_impl $libc_ver)." >&2
        exit 1
    fi

    (( check_only )) && exit 0
fi
# systemd rejects apostrophes even inside a quoted ExecStart executable.
# Check after loading rollback options, before staging any files.
if (( with_service )) && [[ $ui_binary == *"'"* ]]; then
    echo "systemd cannot run a binary with an apostrophe in its path. Choose a different --bin-dir or omit --with-service." >&2
    exit 1
fi
(( with_service )) && keys+=(unit)
(( with_autostart )) && keys+=(autostart)

check_ownership
check_startup_files "$with_service" "$with_autostart"
if (( do_rollback )); then
    for key in "${keys[@]}"; do
        if [[ -L $backup_dir/$key || ( -e $backup_dir/$key && ! -f $backup_dir/$key ) ]]; then
            echo "Unsafe backup file: $key" >&2
            exit 1
        fi
    done
    if [[ ! -f $backup_dir/binary || ! -f $backup_dir/ui_binary || ! -f $backup_dir/desktop ]] ||
       ! matches_rendered "$backup_dir/manifest" manifest "$backup_dir"; then
        echo "Backup is incomplete, modified, from an older installer or for different paths. Check --prefix and directory overrides." >&2
        exit 1
    fi
    if (( with_service )) && [[ -f $unit && ! -f $backup_dir/unit ]]; then
        check_unit_inactive
    fi
    if (( dry_run )); then
        echo "Would restore the previous installation from $backup_dir"
        exit 0
    fi
elif (( dry_run )); then
    report_environment
    printf 'Source binaries: %s\n' "$src_dir"
    printf 'Would install:   %s, %s, %s\n' "$binary" "$ui_binary" "$desktop"
    (( with_service )) && printf 'Would install:   %s\n' "$unit"
    (( with_autostart )) && printf 'Would install:   %s\n' "$autostart_file"
    [[ -e $settings ]] && printf 'Would preserve:  %s\n' "$settings" || printf 'Would create:    %s\n' "$settings"
    printf 'Would preserve:  %s\n' "$history_db"
    exit 0
fi

# Stage all writes on the destination filesystems, including new settings.
# Keep independent local copies so a failed rollback is reversible too.
declare -A staged=() previous=()
changed=()
snapshot=
old_backup=
finished=0
cleanup() {
    local status=$? key file
    trap - EXIT INT TERM HUP
    set +e
    if (( ! finished )); then
        for key in "${changed[@]}"; do
            if [[ -n ${previous[$key]:-} ]]; then
                mv -fT -- "${previous[$key]}" "${paths[$key]}" || {
                    echo "Recovery copy retained at ${previous[$key]}" >&2
                    unset 'previous[$key]'
                }
            else
                rm -f -- "${paths[$key]}"
            fi
        done
        if [[ -n $old_backup && -d $old_backup && ! -e $backup_dir ]]; then
            mv -T -- "$old_backup" "$backup_dir"
        fi
        echo "Installation failed. Reverted staged changes." >&2
    fi
    for file in "${staged[@]}" "${previous[@]}"; do rm -f -- "$file"; done
    [[ -z $snapshot ]] || rm -rf -- "$snapshot"
    if (( finished )) && [[ -n $old_backup ]]; then rm -rf -- "$old_backup"; fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

if (( ! do_rollback )); then
    if ! has_libxkbcommon; then
        printf 'Warning: libxkbcommon.so.0 not found. Hint: %s\n' "$(hint_for_family "$(detect_distro_family)")" >&2
    fi
    if [[ -f $binary || -f $ui_binary || -f $desktop || ( $with_service == 1 && -f $unit ) || ( $with_autostart == 1 && -f $autostart_file ) ]]; then
        mkdir -p -- "${backup_dir%/*}"
        snapshot=$(mktemp -d -- "$backup_dir.new.XXXXXX")
        for key in "${keys[@]}"; do
            if [[ -f ${paths[$key]} ]]; then cp -p -- "${paths[$key]}" "$snapshot/$key"; fi
        done
        manifest "$snapshot" > "$snapshot/manifest"
    fi
    [[ -e $settings ]] || keys+=(settings)
fi

for key in "${keys[@]}"; do
    dest=${paths[$key]}
    mkdir -p -- "${dest%/*}"
    if [[ -f $dest ]]; then
        previous[$key]=$(mktemp -- "$dest.old.XXXXXX")
        cp -p -- "$dest" "${previous[$key]}"
    fi
    if (( do_rollback )) && [[ ! -e $backup_dir/$key ]]; then continue; fi
    staged[$key]=$(mktemp -- "$dest.new.XXXXXX")
    tmp=${staged[$key]}
    if (( do_rollback )); then
        cp -p -- "$backup_dir/$key" "$tmp"
        continue
    fi
    case "$key" in
        binary) install -m 0755 -- "$src_lilt" "$tmp" ;;
        ui_binary) install -m 0755 -- "$src_ui" "$tmp" ;;
        desktop)
            digest=$(sha256sum < "${staged[binary]}")
            ui_digest=$(sha256sum < "${staged[ui_binary]}")
            render_desktop "${digest%% *}" "${ui_digest%% *}" > "$tmp"
            chmod 0644 "$tmp" ;;
        settings) install -m 0644 -- packaging/config "$tmp" ;;
        unit) render_unit > "$tmp"; chmod 0644 "$tmp" ;;
        autostart) render_autostart > "$tmp"; chmod 0644 "$tmp" ;;
    esac
done

for key in "${keys[@]}"; do
    changed+=("$key")
    if [[ -n ${staged[$key]:-} ]]; then
        mv -fT -- "${staged[$key]}" "${paths[$key]}"
    else
        rm -f -- "${paths[$key]}"
    fi
done
if [[ -n $snapshot ]]; then
    if [[ -e $backup_dir ]]; then
        old_backup=$(mktemp -d -- "$backup_dir.old.XXXXXX")
        mv -T -- "$backup_dir" "$old_backup"
    fi
    mv -T -- "$snapshot" "$backup_dir"
fi
finished=1
if (( do_rollback )); then
    printf 'Rolled back installation. Retained user config (%s) and history (%s).\n' "$settings" "$history_db"
else
    if (( with_service )); then echo "Installed the optional unit without enabling it."; fi
    if (( with_autostart )); then echo "Installed optional XDG autostart entry at $autostart_file."; fi
    printf 'Shortcut command: %s\n' "$binary"
fi
