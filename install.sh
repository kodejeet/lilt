#!/usr/bin/env bash
# Lilt update format 1
# Run from a checkout, a portable bundle, or a standalone download.
# Standalone installs use verified binaries unless --from-source is requested.
# All changes to the installation are made in this file.
# BEGIN CLI management
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: ./install.sh [OPTIONS]
       ./uninstall.sh [--purge] [--dry-run] [destination options]
       bash install.sh --uninstall [--purge] [destination options]

  --with-service     Install the systemd user unit without enabling it
  --with-autostart   Install an XDG autostart entry
  --from-source      Build with Cargo using locked dependencies
  --source DIR       Require a specific prebuilt lilt and lilt-ui pair
  --check            Inspect session, installation and any --source without changes
  --dry-run          Preview the operation without writing files
  --rollback         Restore the last upgrade, keeping settings and history
  --uninstall        Remove Lilt, its icons and managed startup files
  --purge            Also delete settings, theme, history and upgrade backup
                     (only with uninstall)
  --prefix DIR       Use a custom prefix (default: $HOME/.local)
  --bin-dir DIR      Override the executable directory
  --data-dir DIR     Override the data directory for desktop entries and icons
  --config-dir DIR   Override the user configuration directory
  --systemd-dir DIR  Override the systemd user unit directory
  -h, --help         Show this help
EOF
}

die() {
    printf 'Error: %s\n' "$*" >&2
    exit 1
}

report() {
    printf '  %-22s %s\n' "$1" "$2"
}

parse_options() {
    with_service=0
    with_autostart=0
    check_only=0
    dry_run=0
    do_rollback=0
    uninstall=0
    purge=0
    from_source=0
    src_override=""
    LILT_PREFIX_EXPLICIT=0
    LILT_PREFIX=""
    LILT_BIN_DIR=""
    LILT_DATA_DIR=""
    LILT_CONFIG_DIR=""
    LILT_SYSTEMD_DIR=""

    while (( $# )); do
        case $1 in
            --prefix|--bin-dir|--data-dir|--config-dir|--systemd-dir|--source)
                [[ -n ${2:-} && $2 != --* ]] || die "$1 requires a directory."
                ;;
        esac
        case $1 in
            --uninstall) uninstall=1 ;;
            --purge) purge=1 ;;
            --with-service) with_service=1 ;;
            --with-autostart) with_autostart=1 ;;
            --prefix) LILT_PREFIX=$2; LILT_PREFIX_EXPLICIT=1; shift ;;
            --bin-dir) LILT_BIN_DIR=$2; shift ;;
            --data-dir) LILT_DATA_DIR=$2; shift ;;
            --config-dir) LILT_CONFIG_DIR=$2; shift ;;
            --systemd-dir) LILT_SYSTEMD_DIR=$2; shift ;;
            --from-source) from_source=1 ;;
            --source) src_override=$2; shift ;;
            --check) check_only=1 ;;
            --dry-run) dry_run=1 ;;
            --rollback) do_rollback=1 ;;
            -h|--help) usage; exit 0 ;;
            *) usage >&2; die "Unknown option: $1" ;;
        esac
        shift
    done
    if (( from_source )) && { (( uninstall || do_rollback || check_only )) || [[ -n $src_override ]]; }; then
        die "Do not combine --from-source with --source, --check, --uninstall or --rollback."
    fi
    if (( purge && ! uninstall )); then
        die "Use ./uninstall.sh --purge to remove Lilt and its user data."
    fi
    if (( uninstall && do_rollback )) ||
       { (( uninstall || do_rollback )) &&
         { (( check_only || with_service || with_autostart )) || [[ -n $src_override ]]; }; }; then
        die "Do not combine an uninstall or rollback with installation options."
    fi
    if (( EUID == 0 && ! LILT_PREFIX_EXPLICIT )); then
        die "Run as your desktop user (or pass --prefix DIR for a system prefix)."
    fi
}

resolve_paths() {
    : "${HOME:?HOME is required}"

    prefix=${LILT_PREFIX:-}
    opt_bin_dir=${LILT_BIN_DIR:-}
    opt_data_dir=${LILT_DATA_DIR:-}
    opt_config_dir=${LILT_CONFIG_DIR:-}
    opt_systemd_dir=${LILT_SYSTEMD_DIR:-}

    data=${opt_data_dir:-${XDG_DATA_HOME:-$HOME/.local/share}}
    config=${opt_config_dir:-${XDG_CONFIG_HOME:-$HOME/.config}}
    state=${XDG_STATE_HOME:-$HOME/.local/state}

    if [[ -n $prefix ]]; then
        bin_dir=${opt_bin_dir:-$prefix/bin}
        data=${opt_data_dir:-$prefix/share}
        unit_dir=${opt_systemd_dir:-$prefix/lib/systemd/user}
    else
        bin_dir=${opt_bin_dir:-$HOME/.local/bin}
        unit_dir=${opt_systemd_dir:-$config/systemd/user}
    fi

    binary=$bin_dir/lilt
    ui_binary=$bin_dir/lilt-ui
    desktop=$data/applications/local.lilt.Launcher.desktop
    icon_root=$data/icons/hicolor
    icon_keys=(icon16 icon24 icon32 icon48 icon64 icon96 icon128 icon256)
    # Preserve manifest order for upgrades and rollbacks from 13-size installs.
    all_icons=()
    declare -gA paths=() icon_digests=()
    local size key
    for size in 16 22 24 32 36 48 64 72 96 128 192 256 512; do
        key=icon$size
        all_icons+=("$key")
        paths[$key]=$icon_root/${size}x${size}/apps/local.lilt.Launcher.png
    done
    settings=$config/lilt/config
    history_db=$state/lilt/history.sqlite3
    theme_file=$state/lilt/theme
    unit=$unit_dir/lilt.service
    autostart_file=$config/autostart/local.lilt.Launcher.desktop
    backup_dir=$state/lilt/install-backup
    paths[binary]=$binary
    paths[ui_binary]=$ui_binary
    paths[desktop]=$desktop
    paths[settings]=$settings
    paths[unit]=$unit
    paths[autostart]=$autostart_file
}

validate_paths() {
    local path
    if [[ $backup_dir != /* || $backup_dir =~ [[:cntrl:]] || -L $backup_dir || ( -e $backup_dir && ! -d $backup_dir ) ]]; then
        printf 'Refusing unsafe backup directory: %s\n' "$backup_dir" >&2
        exit 1
    fi
    local key parent
    for key in "${all_icons[@]}"; do
        parent=${paths[$key]%/*}
        if [[ -L $icon_root || -L ${parent%/*} || -L $parent ]]; then
            die "Refusing to manage icons through a symlink: $parent"
        fi
    done
    for path in "${paths[@]}"; do
        if [[ $path != /* || $path =~ [[:cntrl:]] || -L $path || ( -e $path && ! -f $path ) ]]; then
            printf 'Refusing unsafe path: %s\n' "$path" >&2
            exit 1
        fi
    done
}

# Refuse to overwrite or remove files owned by a system package manager.
check_package_owner() {
    local key path owners
    local -a existing=()
    for key in binary ui_binary desktop unit autostart "${all_icons[@]}"; do
        path=${paths[$key]}
        if [[ -e $path ]]; then existing+=("$path"); fi
    done
    (( ${#existing[@]} )) || return 0
    # Scan the dpkg database once. Mixed owned/unowned arguments return
    # non-zero even when dpkg has printed a matching package.
    if command -v dpkg >/dev/null 2>&1; then
        owners=$(dpkg -S -- "${existing[@]}" 2>/dev/null || true)
        [[ -z $owners ]] || die "Refusing to modify files owned by a dpkg package: $owners"
    fi
    for path in "${existing[@]}"; do
        if command -v rpm >/dev/null 2>&1 && rpm -qf -- "$path" >/dev/null 2>&1; then
            printf 'Refusing to modify %s: owned by an RPM package. Use dnf/zypper/rpm to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
        if command -v pacman >/dev/null 2>&1 && pacman -Qo -- "$path" >/dev/null 2>&1; then
            printf 'Refusing to modify %s: owned by a pacman package. Use pacman to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
        if command -v apk >/dev/null 2>&1 && apk info --who-owns "$path" >/dev/null 2>&1; then
            printf 'Refusing to modify %s: owned by an apk package. Use apk to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
        if command -v xbps-query >/dev/null 2>&1 && [[ -n $(xbps-query -o "$path" 2>/dev/null || true) ]]; then
            printf 'Refusing to modify %s: owned by an XBPS package. Use xbps to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
        if command -v qfile >/dev/null 2>&1 && qfile -q "$path" >/dev/null 2>&1; then
            printf 'Refusing to modify %s: owned by a Portage package. Use emerge to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
    done
}

# The generated desktop entry records the binaries and each installed icon.
# Only replace or remove files that still belong to this installation.
check_ownership() {
    check_package_owner
    local dispatcher_hash='' ui_hash='' digest key name value legacy=0
    if [[ -f $desktop ]]; then
        dispatcher_hash=$(sed -n 's/^X-Lilt-SHA256=//p' "$desktop")
        ui_hash=$(sed -n 's/^X-Lilt-UI-SHA256=//p' "$desktop")
        # Only accept the exact pre-Breakout template as a legacy install.
        if grep -Fxq 'Icon=system-search-symbolic' "$desktop"; then legacy=1; fi
        while IFS='=' read -r name value; do
            if [[ $value =~ ^[0-9a-f]{64}$ && $name =~ ^X-Lilt-Icon-([0-9]+)-SHA256$ ]]; then
                icon_digests[icon${BASH_REMATCH[1]}]=$value
            fi
        done < "$desktop"
        if [[ ! $dispatcher_hash =~ ^[0-9a-f]{64}$ || ! $ui_hash =~ ^[0-9a-f]{64}$ ]] ||
           ! matches_rendered "$desktop" render_desktop "$dispatcher_hash" "$ui_hash" "$legacy"; then
            echo "Unmanaged or modified desktop entry: $desktop" >&2
            exit 1
        fi
    fi
    for key in "${all_icons[@]}"; do
        [[ -f ${paths[$key]} ]] || continue
        digest=$(sha256sum < "${paths[$key]}")
        [[ ${digest%% *} == "${icon_digests[$key]:-}" ]] ||
            die "Unmanaged or modified icon: ${paths[$key]}"
    done
    if [[ -f $binary ]]; then
        digest=$(sha256sum < "$binary")
        if [[ ${digest%% *} != "$dispatcher_hash" ]]; then
            echo "Unmanaged or modified binary: $binary" >&2
            exit 1
        fi
    fi
    if [[ -f $ui_binary ]]; then
        digest=$(sha256sum < "$ui_binary")
        if [[ ${digest%% *} != "$ui_hash" ]]; then
            echo "Unmanaged or modified UI binary: $ui_binary" >&2
            exit 1
        fi
    fi
}

# END CLI management

# BEGIN CLI management
detect_host_arch() {
    case "$(uname -m)" in
        x86_64|amd64) echo "x86_64" ;;
        aarch64|arm64) echo "aarch64" ;;
        *) uname -m ;;
    esac
}

# END CLI management

detect_distro_family() {
    if [[ ! -r /etc/os-release ]]; then
        echo "unknown"
        return
    fi
    local id="" id_like="" line val
    while IFS= read -r line || [[ -n $line ]]; do
        case "$line" in
            ID=*)
                val=${line#ID=}
                val=${val#\"}; val=${val%\"}; val=${val#\'}; val=${val%\'}
                id=${val,,}
                ;;
            ID_LIKE=*)
                val=${line#ID_LIKE=}
                val=${val#\"}; val=${val%\"}; val=${val#\'}; val=${val%\'}
                id_like=${val,,}
                ;;
        esac
    done < /etc/os-release
    local combined=" $id $id_like "
    case "$combined" in
        *" nixos "*) echo "nixos" ;;
        *" alpine "*) echo "alpine" ;;
        *" void "*) echo "void" ;;
        *" gentoo "*) echo "gentoo" ;;
        *" debian "*|*" ubuntu "*|*" linuxmint "*|*" pop "*) echo "debian" ;;
        *" fedora "*|*" rhel "*|*" centos "*|*" almalinux "*|*" rocky "*) echo "fedora" ;;
        *" suse "*|*" opensuse "*|*" sles "*) echo "opensuse" ;;
        *" arch "*|*" manjaro "*|*" endeavouros "*) echo "arch" ;;
        *) echo "unknown" ;;
    esac
}

# Prints "<impl> <version>" (e.g. "glibc 2.39", "musl unknown", "unknown unknown").
# BEGIN CLI management
detect_libc() {
    local out="" first=""
    # Some minimal glibc installations omit ldd. Query the running libc
    # directly when possible, without parsing distribution release numbers.
    if out=$(getconf GNU_LIBC_VERSION 2>/dev/null) &&
       [[ $out =~ ^glibc[[:space:]]+([0-9]+\.[0-9]+(\.[0-9]+)?)$ ]]; then
        echo "glibc ${BASH_REMATCH[1]}"
        return
    fi
    if command -v ldd >/dev/null 2>&1; then
        out=$(ldd --version 2>&1 || true)
        if [[ ${out,,} == *musl* ]]; then
            local mver="unknown"
            if [[ $out =~ [Vv]ersion[[:space:]]+([0-9]+\.[0-9]+(\.[0-9]+)?) ]]; then
                mver=${BASH_REMATCH[1]}
            fi
            echo "musl $mver"
            return
        fi
        IFS= read -r first <<< "$out" || true
        if [[ ${first,,} == *glibc* || ${first,,} == *'gnu libc'* ]] &&
           [[ $first =~ ([0-9]+\.[0-9]+(\.[0-9]+)?)$ ]]; then
            echo "glibc ${BASH_REMATCH[1]}"
            return
        fi
    fi
    if [[ -e /lib/ld-musl-x86_64.so.1 || -e /lib/ld-musl-aarch64.so.1 ]]; then
        echo "musl unknown"
    else
        echo "unknown unknown"
    fi
}

# END CLI management

version_le() {
    local re='^([0-9]{1,6})\.([0-9]{1,6})(\.([0-9]{1,6}))?$'
    [[ $1 =~ $re ]] || return 1
    local a=$((10#${BASH_REMATCH[1]})) b=$((10#${BASH_REMATCH[2]})) c=$((10#${BASH_REMATCH[4]:-0}))
    [[ $2 =~ $re ]] || return 1
    local x=$((10#${BASH_REMATCH[1]})) y=$((10#${BASH_REMATCH[2]})) z=$((10#${BASH_REMATCH[4]:-0}))
    (( a < x || (a == x && (b < y || (b == y && c <= z))) ))
}

# Inspect without executing the candidate. GNU readelf output is locale-sensitive.
binary_compatible() {
    local file=$1 host_arch=$2 libc_impl=$3 libc_ver=$4 info line v seen=0
    command -v readelf >/dev/null 2>&1 || {
        echo "Cannot verify $file: install binutils (readelf required)." >&2
        return 1
    }
    if ! info=$(LC_ALL=C readelf -W -h -l -d -V -- "$file") ||
       [[ ! $info =~ Class:[[:space:]]+ELF64 || $info != *"little endian"* ||
          ! $info =~ Type:[[:space:]]+(DYN|EXEC) || $info != *"(NEEDED)"* ]]; then
        echo "Cannot read a supported ELF executable from $file." >&2
        return 1
    fi
    if [[ $info == *"(RELR)"* || $info == *GLIBC_ABI_DT_RELR* ]]; then
        echo "$file: packed relocations (DT_RELR) are unsupported by the portable installer." >&2
        return 1
    fi
    case "$host_arch" in
        x86_64) [[ $info =~ Machine:[[:space:]]+Advanced[[:space:]]Micro[[:space:]]Devices[[:space:]]X86-64 ]] ;;
        aarch64) [[ $info =~ Machine:[[:space:]]+AArch64 ]] ;;
        *) false ;;
    esac || { echo "$file: missing or incompatible ELF machine for $host_arch." >&2; return 1; }

    if [[ $libc_impl == musl && $info == *"Requesting program interpreter: /"*ld-musl-*.so.1\]* &&
          $info == *"Shared library: [libc.musl-$host_arch.so.1]"* &&
          $info != *"Shared library: [libc.so.6]"* ]]; then
        # Alpine ARM64's libgcc_s exports frame registration under GLIBC_2.0.
        # Check each version's provider instead of accepting this name globally.
        local provider=''
        while IFS= read -r line; do
            if [[ $line =~ File:[[:space:]]+([^[:space:]]+) ]]; then
                provider=${BASH_REMATCH[1]}
            elif [[ $line =~ Name:[[:space:]]+(GLIBC_[^[:space:]]+) ]]; then
                [[ $host_arch == aarch64 && $provider == libgcc_s.so.1 &&
                   ${BASH_REMATCH[1]} == GLIBC_2.0 ]] ||
                    { echo "$file: unexpected glibc dependency via $provider" >&2; return 1; }
            fi
        done <<< "$info"
        return 0
    fi
    if [[ $libc_impl != glibc || $info != *"Requesting program interpreter: /"*ld-linux-*.so.*\]* ||
          $info != *"Shared library: [libc.so.6]"* ]]; then
        echo "$file: unknown or incompatible ELF interpreter for $libc_impl." >&2
        return 1
    fi
    while IFS= read -r line; do
        [[ $line == *"Name: GLIBC_"* ]] || continue
        v=${line#*Name: GLIBC_}
        v=${v%%[[:space:]]*}
        if ! version_le "$v" "$libc_ver"; then
            echo "$file: unsupported GLIBC_$v (host glibc $libc_ver)." >&2
            return 1
        fi
        seen=1
    done <<< "$info"
    (( seen )) || { echo "$file: missing glibc version information." >&2; return 1; }
}

xkbcommon_in_cache() {
    # Drain the entire cache. With pipefail, grep -q can leave ldconfig
    # writing to a closed pipe and turn a match into a false negative.
    ldconfig -p 2>/dev/null | grep -E '^[[:space:]]*libxkbcommon\.so\.0[[:space:]]' >/dev/null
}

has_libxkbcommon() {
    if command -v ldconfig >/dev/null && xkbcommon_in_cache; then return 0; fi
    local dir
    local -a dirs
    IFS=':;' read -r -a dirs <<< "${LD_LIBRARY_PATH:-}"
    for dir in "${dirs[@]}" /lib /usr/lib /usr/lib64 /usr/local/lib \
               /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu \
               /lib/x86_64-linux-gnu /lib/aarch64-linux-gnu; do
        [[ $dir == /* && -f $dir/libxkbcommon.so.0 ]] && return 0
    done
    return 1
}

detect_service_manager() {
    if command -v systemctl >/dev/null 2>&1; then
        if systemctl --user show-environment >/dev/null 2>&1; then
            echo "systemd-user"
        else
            echo "systemd-inactive"
        fi
    elif command -v rc-service >/dev/null 2>&1 || command -v openrc >/dev/null 2>&1; then
        echo "openrc"
    elif command -v sv >/dev/null 2>&1 && [[ -d /etc/sv || -d /var/service ]]; then
        echo "runit"
    elif command -v s6-svscan >/dev/null 2>&1; then
        echo "s6"
    else
        echo "none"
    fi
}

hint_for_family() {
    local family=$1
    case "$family" in
        debian) echo "sudo apt install libxkbcommon0 libglib2.0-bin fontconfig fonts-dejavu-core librsvg2-bin dbus" ;;
        fedora) echo "sudo dnf install libxkbcommon glib2 fontconfig dejavu-sans-fonts librsvg2-tools dbus" ;;
        opensuse) echo "sudo zypper install libxkbcommon0 glib2-tools fontconfig dejavu-fonts rsvg-convert dbus-1" ;;
        arch) echo "sudo pacman -S libxkbcommon glib2 fontconfig ttf-dejavu librsvg dbus" ;;
        alpine) echo "sudo apk add libxkbcommon fontconfig ttf-dejavu dbus (optional: glib librsvg)" ;;
        void) echo "sudo xbps-install libxkbcommon fontconfig dejavu-fonts-ttf dbus (optional: glib librsvg)" ;;
        gentoo) echo "emerge x11-libs/libxkbcommon media-libs/fontconfig media-fonts/dejavu sys-apps/dbus" ;;
        nixos) echo "Use flake.nix / nix develop or add libxkbcommon, glib, fontconfig, librsvg, and dbus" ;;
        *) echo "Install libxkbcommon.so.0, fontconfig, a sans-serif font, dbus, and optionally gio/gdbus/rsvg-convert" ;;
    esac
}

desktop_session() {
    printf '%s' "${XDG_CURRENT_DESKTOP:-${XDG_SESSION_DESKTOP:-${DESKTOP_SESSION:-unknown}}}"
}

shortcut_hint() {
    local session
    session=$(desktop_session)
    printf 'Shortcut command: %s\n' "$binary"
    if [[ :${session,,}: == *:niri:* && $binary != *['"\']* ]]; then
        echo 'Niri: add this inside the existing binds block in config.kdl if Alt+Space is free:'
        printf '    Alt+Space { spawn "%s"; }\n' "$binary"
    else
        echo 'Assign Alt+Space to this command in your desktop or window manager settings.'
    fi
    echo 'Lilt leaves your shortcuts unchanged. No service is required for on-demand use.'
}

# Inspect the chosen destination without running its binaries or requiring a checkout.
report_installation() {
    local path digest
    printf 'Session:         %s (%s)\n' "$(desktop_session)" "${XDG_SESSION_TYPE:-unknown}"
    printf 'Wayland display: %s\n' "${WAYLAND_DISPLAY:-unset}"
    printf 'X11 display:     %s\n' "${DISPLAY:-unset}"
    printf 'Backend request: %s (Wayland shell: %s)\n' "${LILT_BACKEND:-auto}" "${LILT_WAYLAND_SHELL:-auto}"
    printf 'lilt on PATH:    %s\n' "$(type -P lilt || echo 'not found')"
    for path in "$binary" "$ui_binary"; do
        if [[ ! -f $path ]]; then
            report 'Missing' "$path"
        elif [[ ! -x $path ]]; then
            report 'Not executable' "$path"
        else
            report 'Executable' "$path"
            if command -v sha256sum >/dev/null && digest=$(sha256sum < "$path"); then
                report 'SHA-256' "${digest%% *}"
            fi
        fi
    done
    if [[ -x $binary && -x $ui_binary ]]; then shortcut_hint; fi
}

report_environment() {
    local host_arch libc_info libc_impl libc_ver family svc path status
    local missing_req=() missing_opt=()
    host_arch=$(detect_host_arch)
    libc_info=$(detect_libc)
    libc_impl=${libc_info%% *}
    libc_ver=${libc_info#* }
    family=$(detect_distro_family)
    svc=$(detect_service_manager)

    printf 'Architecture:    %s\n' "$host_arch"
    printf 'Libc:            %s %s\n' "$libc_impl" "$libc_ver"
    printf 'Distro family:   %s\n' "$family"
    if [[ -e /run/ostree-booted ]]; then
        printf 'Immutable root:  ostree (recommend per-user ~/.local install)\n'
    fi
    printf 'Service manager: %s\n' "$svc"
    printf 'Target prefix:   %s\n' "${prefix:-$HOME/.local}"
    printf 'Bin directory:   %s\n' "$bin_dir"
    printf 'Desktop entry:   %s\n' "$desktop"
    printf 'App icons:       %s (%s sizes)\n' "$icon_root" "${#icon_keys[@]}"
    printf 'User config:     %s\n' "$settings"
    printf 'Launch history:  %s\n' "$history_db"
    for path in "$unit" "$autostart_file"; do
        status='Absent (optional)'
        if [[ -f $path ]]; then status='Present (optional)'; fi
        report "$status" "$path"
    done
    if (( check_only )); then report_installation; fi

    has_libxkbcommon || missing_req+=("libxkbcommon.so.0")
    command -v gio >/dev/null 2>&1 || missing_opt+=("gio")
    command -v gdbus >/dev/null 2>&1 || missing_opt+=("gdbus")
    command -v fc-match >/dev/null 2>&1 || missing_opt+=("fc-match")
    if command -v rsvg-convert >/dev/null 2>&1; then
        printf 'SVG icons:       rsvg-convert\n'
    else
        printf 'SVG icons:       built-in vector renderer (text and embedded images require rsvg-convert)\n'
    fi
    if (( ${#missing_req[@]} > 0 )); then
        printf 'Missing required runtime libraries: %s\n' "${missing_req[*]}" >&2
        printf 'Hint: %s\n' "$(hint_for_family "$family")" >&2
    fi
    if (( ${#missing_opt[@]} > 0 )); then
        printf 'Missing optional helpers: %s\n' "${missing_opt[*]}" >&2
    fi
}

# BEGIN CLI management
render_desktop() {
    local line key legacy=${3:-0}
    local -a rendered_icons=("${icon_keys[@]}")
    if (( ${#icon_digests[@]} > ${#icon_keys[@]} )); then
        rendered_icons=("${all_icons[@]}")
    fi
    while IFS= read -r line; do
        if [[ $line == Exec=* ]]; then printf 'Exec="%s"\n' "$binary"
        elif (( legacy )) && [[ $line == Icon=* ]]; then echo 'Icon=system-search-symbolic'
        elif (( legacy )) && [[ $line == StartupWMClass=* ]]; then continue
        else printf '%s\n' "$line"; fi
    done < packaging/local.lilt.Launcher.desktop
    printf 'X-Lilt-SHA256=%s\nX-Lilt-UI-SHA256=%s\n' "$1" "$2"
    if (( ! legacy )); then
        for key in "${rendered_icons[@]}"; do
            [[ -n ${icon_digests[$key]:-} ]] || return 1
            printf 'X-Lilt-Icon-%s-SHA256=%s\n' "${key#icon}" "${icon_digests[$key]}"
        done
    fi
}

# A directory timestamp invalidates theme lookups. Rebuild a pre-existing
# index when possible, without creating or deleting a shared user cache.
refresh_icons() {
    local helper
    [[ -d $icon_root ]] || return 0
    touch -c -- "$icon_root" || echo "Warning: could not refresh $icon_root" >&2
    [[ -f $icon_root/icon-theme.cache && ! -L $icon_root/icon-theme.cache ]] || return 0
    for helper in gtk-update-icon-cache gtk4-update-icon-cache; do
        if command -v "$helper" >/dev/null; then
            if "$helper" -q -f -t "$icon_root"; then
                report 'Refreshed icon cache' "$icon_root"
            else
                echo "Warning: could not refresh the icon cache at $icon_root" >&2
            fi
            return 0
        fi
    done
}

render_unit() {
    local line
    while IFS= read -r line; do
        if [[ $line != ExecStart=* || $ui_binary == "$HOME/.local/bin/lilt-ui" ]]; then
            printf '%s\n' "$line"
        elif [[ $ui_binary == *" "* || $ui_binary == *"'"* ]]; then
            printf 'ExecStart="%s" --resident\n' "$ui_binary"
        else
            printf 'ExecStart=%s --resident\n' "$ui_binary"
        fi
    done < packaging/lilt.service
}

render_autostart() {
    local line legacy=${1:-0}
    while IFS= read -r line; do
        if (( legacy )) && [[ $line == Icon=* ]]; then continue; fi
        if [[ $line == Exec=* ]]; then printf 'Exec="%s" --resident\n' "$ui_binary"
        else printf '%s\n' "$line"; fi
    done < packaging/autostart/local.lilt.Launcher.desktop
}

matches_rendered() {
    local path=$1 actual expected
    shift
    actual=$(sha256sum < "$path") || return 1
    expected=$("$@" | sha256sum) || return 1
    [[ $actual == "$expected" ]]
}

check_startup_files() {
    if (( $1 )) && [[ -f $unit ]] && ! matches_rendered "$unit" render_unit; then
        echo "Modified unit: $unit. Back up and move the edited file before continuing." >&2
        exit 1
    fi
    if (( $2 )) && [[ -f $autostart_file ]] &&
       ! matches_rendered "$autostart_file" render_autostart &&
       ! matches_rendered "$autostart_file" render_autostart 1; then
        echo "Modified autostart entry: $autostart_file. Back up and move the edited file before continuing." >&2
        exit 1
    fi
}

# END CLI management

# Keep commit and digest for pre-beta updaters using GitHub commit archives.
# New clients download the exact assets attached to the published release.
download_source() {
    local commit=UNSTAMPED
    local digest=UNSTAMPED
    local release=UNSTAMPED
    local source_hash=UNSTAMPED
    local bundles="
# BUNDLE_PINS
"
    start_download
    if [[ $commit == UNSTAMPED ]]; then read_channel; fi
    validate_release
    report 'Release' "$release ($commit)"
    if (( from_source || nix_profile )) || [[ -n $src_override ]]; then
        unpack_source "$commit" "$source_hash"
    else
        unpack_bundle "$release" "$bundles"
    fi
}

# BEGIN CLI management
start_download() {
    work=$(mktemp -d)
    if [[ $work != /* ]]; then work=$PWD/$work; fi
    trap 'rm -rf -- "$work"' EXIT
    cd -- "$work"
}

fetch_https() {
    local url=$1 dest=$2
    if command -v curl >/dev/null; then
        curl -qfsSL --proto '=https' --proto-redir '=https' --tlsv1.2 --connect-timeout 15 --max-time 300 -o "$dest" "$url"
    elif command -v wget >/dev/null; then
        wget --https-only --timeout=30 --tries=2 -nv -O "$dest" "$url"
    else
        die "Install curl or wget to download Lilt."
    fi
}

validate_release() {
    [[ $release =~ ^v[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}$ &&
       $commit =~ ^[0-9a-f]{40}$ && $source_hash =~ ^[0-9a-f]{64}$ ]] ||
        die 'Invalid Lilt update information. Kept the current installation.'
}

# Published releases only, including the current beta. Read data, never code.
read_channel() {
    local line
    fetch_https https://kodejeet.github.io/lilt/latest channel
    line=$(sed -n '/^# lilt-release /p' channel)
    [[ $line =~ ^#\ lilt-release\ ([^[:space:]]+)\ ([0-9a-f]{40})\ ([0-9a-f]{64})$ ]] ||
        die 'Invalid Lilt update information. Kept the current installation.'
    release=${BASH_REMATCH[1]}
    commit=${BASH_REMATCH[2]}
    source_hash=${BASH_REMATCH[3]}
    bundles=$(sed -n '/^# lilt-bundle /p' channel)
    validate_release
}

display_bytes() {
    local hundredths=$(( ($1 + 5000) / 10000 ))
    printf '%d.%02d MB (%d bytes)' "$((hundredths / 100))" "$((hundredths % 100))" "$1"
}

# Only a known target, digest and byte count come from the index. Never take
# a download URL or an arbitrary shell command from a remote manifest.
unpack_bundle() {
    local tag=$1 index=$2 arch libc target marker label name hash bytes extra
    local expected='' size='' tool
    arch=$(detect_host_arch)
    libc=$(detect_libc)
    target="$arch-${libc%% *}"
    case "$target" in
        x86_64-glibc|x86_64-musl|aarch64-glibc|aarch64-musl) ;;
        *) die "No binary for $target. Try the installer with --from-source." ;;
    esac
    while read -r marker label name hash bytes extra; do
        [[ $marker == '#' && $label == lilt-bundle && $name == "$target" ]] || continue
        [[ -z $expected && -z $extra && $hash =~ ^[0-9a-f]{64}$ && $bytes =~ ^[1-9][0-9]{0,8}$ ]] ||
            die "Invalid binary metadata for $target."
        expected=$hash
        size=$bytes
    done <<< "$index"
    [[ -n $expected ]] || die "No verified binary for $target. Use --from-source to compile explicitly."
    report "Download ($target)" "$(display_bytes "$size")"
    if [[ ${3:-} == preview ]]; then return; fi
    for tool in tar gzip sha256sum readelf; do
        command -v "$tool" >/dev/null || die "Missing required command: $tool"
    done
    fetch_https "https://github.com/kodejeet/lilt/releases/download/$tag/lilt-${tag#v}-linux-$target.tar.gz" bundle.tar.gz ||
        die 'Download failed. Retry with the latest installer or use --from-source.'
    printf '%s  bundle.tar.gz\n' "$expected" | sha256sum -c -
    [[ $(wc -c < bundle.tar.gz) == "$size" ]] || die 'Unexpected binary archive size.'
    mkdir bundle
    tar --no-same-owner --no-same-permissions -xzf bundle.tar.gz --strip-components=1 -C bundle
    cd bundle
    [[ -x bin/lilt && -x bin/lilt-ui && -f packaging/local.lilt.Launcher.desktop ]] ||
        die "Incomplete binary archive for $target."
}

unpack_source() {
    local tool commit=$1 digest=$2
    for tool in tar gzip sha256sum; do
        command -v "$tool" >/dev/null || die "Missing required command: $tool"
    done
    echo 'Install size will be calculated after compilation.'
    printf 'Downloading Lilt source %s\n' "$commit"
    fetch_https "https://github.com/kodejeet/lilt/releases/download/$release/lilt-${release#v}.tar.gz" source.tar.gz
    printf '%s  source.tar.gz\n' "$digest" | sha256sum -c -
    report 'Source archive' "$(display_bytes "$(wc -c < source.tar.gz)")"
    mkdir source
    tar --no-same-owner --no-same-permissions -xzf source.tar.gz --strip-components=1 -C source
    cd source
    [[ -f Cargo.toml && -f Cargo.lock && -f install.sh ]] || die "Incomplete source archive."
    export LILT_BUILD_COMMIT=$commit
}
# END CLI management

build_source() {
    local tool
    for tool in cargo rustc cc pkg-config readelf; do
        command -v "$tool" >/dev/null || die "Missing required command: $tool"
    done
    pkg-config --exists xkbcommon ||
        die "Install libxkbcommon development files (libxkbcommon-dev on Debian/Ubuntu)."
    printf 'Building lilt and lilt-ui with Cargo (locked dependencies)\n'
    cargo build --quiet --locked --release --bins --target-dir target
}

check_pair() {
    local dir=$1
    if [[ ! -x $dir/lilt || ! -x $dir/lilt-ui ]]; then
        printf 'Expected executable lilt and lilt-ui in %s.\n' "$dir" >&2
        return 1
    fi
    binary_compatible "$dir/lilt" "$host_arch" "$libc_impl" "$libc_ver" &&
        binary_compatible "$dir/lilt-ui" "$host_arch" "$libc_impl" "$libc_ver"
}

select_source() {
    local candidate reason newer
    if [[ -n $src_override ]]; then
        src_dir=$src_override
        check_pair "$src_dir" || die "Cannot use the requested --source. Rebuild the pair or choose a different directory."
        return
    fi
    local -a candidates=("$PWD/bin" "$PWD/target/release" "$PWD/target/portable")
    if (( from_source )); then candidates=(); fi
    for candidate in "${candidates[@]}"; do
        [[ -e $candidate/lilt || -e $candidate/lilt-ui ]] || continue
        if ! reason=$(check_pair "$candidate" 2>&1); then
            report 'Skipping' "$candidate" >&2
            report 'Reason' "${reason//"$candidate/"/}" >&2
            continue
        fi
        if [[ -f Cargo.toml && -d src ]]; then
            newer=$(find src Cargo.toml Cargo.lock build.rs install.sh packaging/lilt.service \
                packaging/local.lilt.Launcher.desktop packaging/autostart/local.lilt.Launcher.desktop -type f \
                \( -newer "$candidate/lilt" -o -newer "$candidate/lilt-ui" \) -print -quit)
            if [[ -n $newer ]]; then
                report 'Skipping' "$candidate (older than $newer)" >&2
                continue
            fi
        fi
        src_dir=$candidate
        return
    done
    [[ -f Cargo.toml && -d src ]] || die "No compatible pair found. Supply --source DIR or use a complete Lilt checkout."
    src_dir=$PWD/target/release
    if (( dry_run )); then
        would_build=1
        report 'Would build' "$src_dir"
        report 'Install size' 'Available after compilation'
    else
        build_source
        check_pair "$src_dir" || die "The new build is incompatible with this host."
    fi
}

# BEGIN CLI management
# Only touch the service that belongs to this installation. A system package
# or another prefix may have a unit with exactly the same name.
stop_user_service() {
    local user_units="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    local link="$user_units/graphical-session.target.wants/lilt.service"
    local fragment='' enabled=0 active=0
    [[ -f $unit ]] || return 0
    if [[ -L $link && $link -ef $unit ]]; then
        enabled=1
    elif [[ $unit != "$user_units/lilt.service" ]]; then
        return 0
    elif [[ -L $link ]]; then
        die "A different service owns $link. No files removed."
    fi
    if ! command -v systemctl >/dev/null; then
        if (( enabled )); then remove_file "$link"; fi
        return 0
    fi
    systemctl --user is-active --quiet lilt.service 2>/dev/null && active=1
    systemctl --user is-enabled --quiet lilt.service 2>/dev/null && enabled=1
    if (( ! active && ! enabled )); then
        if systemctl --user show-environment >/dev/null 2>&1; then reload=1; fi
        return 0
    fi
    fragment=$(systemctl --user show --property=FragmentPath --value lilt.service 2>/dev/null) ||
        die "Could not verify which lilt.service is loaded. No files removed."
    if [[ -n $fragment && ! $fragment -ef $unit ]]; then
        die "The user manager loaded a different service at $fragment. No files removed."
    fi
    if (( dry_run )); then
        report 'Would stop/disable' 'lilt.service'
        return
    fi
    systemctl --user disable --now lilt.service ||
        die "Could not disable and stop lilt.service. Kept the installation intact."
    report 'Stopped and disabled' 'lilt.service'
    reload=1
}

reload_user_units() {
    if (( reload && ! dry_run )); then
        if systemctl --user daemon-reload; then
            report 'Reloaded' 'systemd user units'
        else
            echo 'Warning: the user manager could not reload unit files.' >&2
        fi
    fi
}

remove_file() {
    local path=$1
    [[ -f $path ]] || return 0
    if (( dry_run )); then
        report 'Would remove' "$path"
    else
        rm -f -- "$path"
        report 'Removed' "$path"
    fi
    removed=1
}

# A purge is explicit permission to remove Lilt data, never an arbitrary
# directory tree, user-supplied LILT_HISTORY path or another prefix's backup.
plan_purge() {
    local path key
    purge_files=("$settings" "$theme_file" "$history_db" "$history_db-wal" "$history_db-shm" "$history_db-journal")
    for path in "$config/lilt" "$state/lilt"; do
        [[ ! -L $path ]] || die "Refusing to purge through a symlink: $path"
    done
    if [[ -d $backup_dir ]]; then
        for key in binary ui_binary desktop unit autostart manifest "${all_icons[@]}"; do
            purge_files+=("$backup_dir/$key")
        done
    fi
    for path in "${purge_files[@]}"; do
        if [[ $path != /* || $path =~ [[:cntrl:]] || -L $path || ( -e $path && ! -f $path ) ]]; then
            die "Refusing unsafe purge path: $path"
        fi
    done
    if [[ -f $backup_dir/manifest ]]; then
        local name destination digest found=0
        while IFS=$'\t' read -r name destination digest; do
            if [[ $name == binary && $destination == "$binary" && -n $digest ]]; then found=1; fi
        done < "$backup_dir/manifest"
        (( found )) || die "The rollback backup belongs to a different installation: $backup_dir"
    fi
}

uninstall_lilt() {
    local key path removed=0 icons_removed=0
    local -a purge_files=()
    check_startup_files 1 1
    if (( purge )); then plan_purge; fi
    if (( purge )); then echo 'Lilt removal including user data'; else echo 'Lilt removal'; fi
    if [[ -f $unit ]]; then
        stop_user_service
        remove_file "$unit"
        reload_user_units
    fi
    for path in "$autostart_file" "$binary" "$ui_binary" "$desktop"; do
        remove_file "$path"
    done
    for key in "${all_icons[@]}"; do
        [[ -f ${paths[$key]} ]] || continue
        remove_file "${paths[$key]}"
        icons_removed=1
    done
    if (( icons_removed && ! dry_run )); then refresh_icons; fi
    if (( purge )); then
        for path in "${purge_files[@]}"; do remove_file "$path"; done
        if (( ! dry_run )); then
            for path in "$backup_dir" "$config/lilt" "$state/lilt"; do
                [[ -d $path ]] || continue
                if rmdir -- "$path" 2>/dev/null; then
                    report 'Removed empty folder' "$path"
                    removed=1
                else
                    report 'Kept folder' "$path"
                fi
            done
        fi
    else
        if [[ -f $settings ]]; then report 'Kept settings' "$settings"; fi
        for path in "$theme_file" "$history_db" "$history_db-wal" "$history_db-shm" "$history_db-journal" "$backup_dir"; do
            if [[ -e $path ]]; then report 'Kept' "$path"; fi
        done
    fi
    if [[ -n ${LILT_HISTORY:-} && $LILT_HISTORY != "$history_db" && -f $LILT_HISTORY ]]; then
        report 'Kept custom history' "$LILT_HISTORY"
    fi
    if (( ! removed )); then echo 'Nothing to remove.'; fi
    echo 'Manual desktop shortcuts are unchanged.'
}

# Read the same pin that controls standalone installs. Never execute the
# downloaded metadata. Only a verified source tree can supply the installer.
update_from_cli() {
    local installed=$1 commit release source_hash bundles fragment
    shift
    (( EUID != 0 )) || die 'Run lilt --update as your regular desktop user.'
    check_startup_files 1 1
    start_download
    read_channel
    if [[ $installed == "$commit" ]]; then
        echo "Lilt is up to date ($release, $commit)."
        return
    fi
    if ! grep -Fxq '# Lilt update format 1' channel; then
        echo 'No compatible update published yet. Kept the current installation.'
        return
    fi
    if (( from_source )); then
        if (( ! dry_run )); then unpack_source "$commit" "$source_hash"; fi
    else
        local mode=install
        if (( dry_run )); then mode=preview; fi
        unpack_bundle "$release" "$bundles" "$mode"
    fi
    if (( dry_run )); then
        report 'Would verify and install' "$release ($commit)"
        return
    fi
    [[ -f uninstall.sh ]] && grep -Fxq '# Lilt update format 1' install.sh ||
        die 'The published snapshot predates self-update. Kept the current installation.'
    if [[ -f $unit ]]; then set -- "$@" --with-service; fi
    if [[ -f $autostart_file ]]; then set -- "$@" --with-autostart; fi
    bash ./install.sh "$@"
    if [[ -f $unit ]] && command -v systemctl >/dev/null &&
       fragment=$(systemctl --user show --property=FragmentPath --value lilt.service 2>/dev/null) &&
       [[ $fragment -ef $unit ]]; then
        systemctl --user try-restart lilt.service ||
            echo 'Restart the Lilt user service to load the update.' >&2
    fi
    echo "Updated Lilt to $release ($commit)."
}

# The dispatcher passes its own resolved path separately from user options.
# Never let a package, checkout or second prefix manage another installation.
manage_from_cli() {
    local executable=$1 installed=$2 operation=$3
    shift 3
    if [[ $operation == --uninstall ]]; then
        parse_options --uninstall "$@"
    else
        parse_options "$@"
        if (( uninstall || do_rollback || check_only || with_service || with_autostart )) ||
           [[ -n $src_override ]]; then
            die 'Use lilt --update with --dry-run, --from-source or destination options.'
        fi
    fi
    if [[ -z $LILT_PREFIX && -z $LILT_BIN_DIR && $executable != "$HOME/.local/bin/lilt" &&
          $executable == */bin/lilt ]]; then
        LILT_PREFIX=${executable%/bin/lilt}
        set -- --prefix "$LILT_PREFIX" "$@"
    fi
    resolve_paths
    validate_paths
    [[ $binary -ef $executable && -f $desktop ]] ||
        die "No matching managed installation. Use your package manager or pass the original destination options."
    check_ownership
    reload=0
    if (( uninstall )); then
        uninstall_lilt
    else
        update_from_cli "$installed" "$@"
    fi
}
# END CLI management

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
    if [[ -n $work ]]; then rm -rf -- "$work"; fi
    exit "$status"
}

# Refresh comments only for recognized templates. Preserve all custom files.
stock_settings() {
    local digest
    [[ -f $settings && ! -L $settings ]] || return 1
    digest=$(sha256sum < "$settings") || return 1
    # Exact stock templates, including the preview's external blur preset.
    case ${digest%% *} in
        a2ef8b133ffa2ed309b55d9809a8c0ea31e44d165c72d713703bbe9cea04dd33|\
        33a9e3b518e57f48889d203db0c8c8a836e6684f5f70a99fda83c7da5d8f1724|\
        a6e0398f2878521178e35208957922e58d7b01098ed8eff00293f09fed081609) return 0 ;;
        *) return 1 ;;
    esac
}

retired_icon() {
    case "$1" in
        icon22|icon36|icon72|icon192|icon512) return 0 ;;
        *) return 1 ;;
    esac
}

file_bytes() {
    local sizes bytes sum=0
    sizes=$(stat -c %s -- "$@") || return 1
    while IFS= read -r bytes; do
        [[ $bytes =~ ^[0-9]+$ ]] || return 1
        sum=$((sum + bytes))
    done <<< "$sizes"
    printf '%s' "$sum"
}

# Estimate a dry run without writing staging files. SHA-256 fields are fixed
# width, so the final desktop entry size is known without hashing any input.
preview_size() (
    local key placeholder total extras
    local -a files=("$src_lilt" "$src_ui")
    printf -v placeholder '%064d' 0
    icon_digests=()
    for key in "${icon_keys[@]}"; do
        files+=("packaging/icons/hicolor/${paths[$key]#"$icon_root/"}")
        icon_digests[$key]=$placeholder
    done
    total=$(file_bytes "${files[@]}")
    extras=$({
        render_desktop "$placeholder" "$placeholder"
        if (( with_service )); then render_unit; fi
        if (( with_autostart )); then render_autostart; fi
        if [[ ! -e $settings ]] || stock_settings; then
            if [[ -f $settings ]] && grep -Fxq 'blur=external' "$settings"; then
                sed 's/^# blur=auto$/blur=external/' packaging/config
            else
                cat packaging/config
            fi
        fi
    } | wc -c)
    report 'Install size' "$(display_bytes "$((total + extras))")"
)

apply_install() {
    local dest key tmp digest ui_digest
    # These are also read by the EXIT trap after the function returns.
    declare -gA staged=() previous=()
    changed=()
    snapshot=
    old_backup=
    finished=0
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
        if [[ ! -e $settings ]] || stock_settings; then keys+=(settings); fi
    fi

    # Ownership of old icons has already been checked. Back them up before
    # retiring them and build the new desktop manifest from scratch.
    icon_digests=()
    for key in "${keys[@]}"; do
        dest=${paths[$key]}
        mkdir -p -- "${dest%/*}"
        if [[ -f $dest ]]; then
            previous[$key]=$(mktemp -- "$dest.old.XXXXXX")
            cp -p -- "$dest" "${previous[$key]}"
        fi
        if (( do_rollback )); then
            [[ -e $backup_dir/$key ]] || continue
        elif retired_icon "$key"; then
            continue
        fi
        staged[$key]=$(mktemp -- "$dest.new.XXXXXX")
        tmp=${staged[$key]}
        if (( do_rollback )); then
            cp -p -- "$backup_dir/$key" "$tmp"
            continue
        fi
        case "$key" in
            binary) install -m 0755 -- "$src_lilt" "$tmp" ;;
            ui_binary) install -m 0755 -- "$src_ui" "$tmp" ;;
            icon*)
                install -m 0644 -- "packaging/icons/hicolor/${dest#"$icon_root/"}" "$tmp"
                digest=$(sha256sum < "$tmp")
                icon_digests[$key]=${digest%% *} ;;
            desktop)
                digest=$(sha256sum < "${staged[binary]}")
                ui_digest=$(sha256sum < "${staged[ui_binary]}")
                render_desktop "${digest%% *}" "${ui_digest%% *}" > "$tmp"
                chmod 0644 "$tmp" ;;
            settings)
                install -m 0644 -- packaging/config "$tmp"
                if [[ -f $dest ]]; then
                    if grep -Fxq 'blur=external' "$dest"; then
                        sed -i 's/^# blur=auto$/blur=external/' "$tmp"
                    fi
                    chmod --reference="$dest" "$tmp"
                fi ;;
            unit) render_unit > "$tmp"; chmod 0644 "$tmp" ;;
            autostart) render_autostart > "$tmp"; chmod 0644 "$tmp" ;;
        esac
    done

    # Include the rendered desktop entry, configuration and any startup files.
    # Sizes are logical file bytes. Backups are kept outside the app payload.
    local total
    total=$(file_bytes "${staged[@]}")
    report 'Install size' "$(display_bytes "$total") in ${#staged[@]} files"
    if [[ -n $snapshot ]]; then
        report 'Rollback backup' "$(display_bytes "$(file_bytes "$snapshot"/*)")"
    fi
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
    refresh_icons

    # Only report changes once all replacements and the snapshot succeeded.
    for key in "${changed[@]}"; do
        if [[ -z ${staged[$key]:-} ]]; then
            [[ -n ${previous[$key]:-} ]] || continue
            report 'Removed' "${paths[$key]}"
        elif (( do_rollback )); then
            report 'Restored' "${paths[$key]}"
        elif [[ -n ${previous[$key]:-} ]]; then
            report 'Replaced' "${paths[$key]}"
        else
            report 'Installed' "${paths[$key]}"
        fi
    done
    if [[ -n $snapshot ]]; then report 'Saved rollback backup' "$backup_dir"; fi
    if [[ -z ${staged[settings]:-} && -f $settings ]]; then report 'Kept settings' "$settings"; fi
    if [[ -f $history_db ]]; then report 'Kept history' "$history_db"; fi
    if (( ! with_service )) && [[ -f $unit ]]; then report 'Kept' "$unit"; fi
    if (( ! with_autostart )) && [[ -f $autostart_file ]]; then report 'Kept' "$autostart_file"; fi
    if (( with_service && ! do_rollback )); then echo 'Service enablement is unchanged.'; fi
    reload_user_units
    shortcut_hint
}

# Use the locked flake from the SHA-verified source on NixOS.
install_nix_profile() {
    command -v nix >/dev/null || die 'NixOS installation requires nix.'
    [[ -f flake.lock && -f flake.nix ]] || die 'Missing locked Lilt flake.'
    if (( dry_run )); then
        report 'Would install' 'lilt into the current Nix profile'
        return
    fi
    nix --extra-experimental-features 'nix-command flakes' profile install \
        --no-update-lock-file "path:$PWD#lilt"
    report 'Installed' 'lilt in the current Nix profile'
    report 'Remove with' 'nix profile remove lilt'
}

main() {
    local nix_profile=0
    parse_options "$@"
    resolve_paths
    validate_paths
    work=""
    reload=0
    local here key src arg
    here=$(dirname -- "${BASH_SOURCE[0]:-bash}")
    if [[ ${BASH_SOURCE[0]:-} == */install.sh || ${BASH_SOURCE[0]:-} == install.sh ]] &&
       [[ -f $here/uninstall.sh ]]; then
        cd -- "$here"
        [[ -f packaging/local.lilt.Launcher.desktop ]] || die 'Missing Lilt packaging files. Use a complete checkout or portable bundle.'
    else
        (( EUID != 0 )) || die 'Run the downloaded installer as your regular Linux desktop user.'
        [[ $(uname -s) == Linux ]] || die 'Lilt requires Linux.'
        if (( check_only )) && [[ -z $src_override ]]; then report_environment; return; fi
        if [[ -n $src_override ]]; then src_override=$(realpath -- "$src_override"); fi
        if [[ $(detect_distro_family) == nixos ]] && (( ! uninstall && ! do_rollback )); then
            for arg in "$@"; do
                case $arg in
                    --from-source|--dry-run) ;;
                    *) die "Custom standalone options do not apply to Nix profiles. Use the Lilt flake." ;;
                esac
            done
            nix_profile=1
        fi
        download_source
        if (( nix_profile )); then install_nix_profile; return; fi
    fi
    if (( uninstall )); then
        check_ownership
        uninstall_lilt
        return
    fi

    if (( check_only )); then
        report_environment
        [[ -n $src_override ]] || exit 0
    else
        check_ownership
    fi

    host_arch=$(detect_host_arch)
    libc_info=$(detect_libc)
    libc_impl=${libc_info%% *}
    libc_ver=${libc_info#* }

    # Quoted Exec supports spaces. Reject special field codes, escapes and
    # control characters instead of generating an ambiguous desktop entry.
    if [[ $binary =~ [[:cntrl:]] || $binary == *['"\$%`=']* ]]; then
        echo "Cannot safely encode this binary path in a desktop entry." >&2
        exit 1
    fi

    # All paths come from validated command-line options, never from a manifest.
    # Stage icons before rendering the desktop entry that records their digests.
    keys=(binary ui_binary "${all_icons[@]}" desktop)

    if (( do_rollback )); then
        if [[ ! -f $backup_dir/manifest || -L $backup_dir || -L $backup_dir/manifest ]]; then
            echo "No safe installation backup found at $backup_dir" >&2
            exit 1
        fi
        # Snapshots made before this installer have no icon records.
        if ! grep -q '^icon[0-9]' "$backup_dir/manifest" &&
           [[ -f $backup_dir/desktop && ! -L $backup_dir/desktop ]] &&
           grep -Fxq 'Icon=system-search-symbolic' "$backup_dir/desktop"; then
            keys=(binary ui_binary desktop)
        fi
        grep -qx 'unit=1' "$backup_dir/manifest" && with_service=1
        grep -qx 'autostart=1' "$backup_dir/manifest" && with_autostart=1
    fi
    # systemd rejects apostrophes even inside a quoted ExecStart executable.
    # Check after loading rollback options, before staging any files.
    if (( with_service )) && [[ $ui_binary == *"'"* ]]; then
        echo "systemd cannot run a binary with an apostrophe in its path. Choose a different --bin-dir or omit --with-service." >&2
        exit 1
    fi
    (( with_service )) && keys+=(unit)
    (( with_autostart )) && keys+=(autostart)

    if (( ! check_only )); then check_startup_files "$with_service" "$with_autostart"; fi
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
            stop_user_service
        fi
        if (( dry_run )); then
            echo "Would restore the previous installation from $backup_dir"
            exit 0
        fi
    else
        if (( ! check_only )); then
            echo 'Lilt installation'
            for key in "${icon_keys[@]}"; do
                src=packaging/icons/hicolor/${paths[$key]#"$icon_root/"}
                [[ -s $src ]] || die "Missing app icon: $src"
            done
        fi
        would_build=0
        select_source
        src_lilt="$src_dir/lilt"
        src_ui="$src_dir/lilt-ui"
        report 'Binary source' "$src_dir"
        if (( check_only )); then return; fi
    fi
    if (( dry_run )); then
        report_environment
        if (( ! would_build )); then preview_size; fi
        for key in "${keys[@]}"; do
            if retired_icon "$key"; then
                if [[ -e ${paths[$key]} ]]; then report 'Would remove' "${paths[$key]}"; fi
            elif [[ -e ${paths[$key]} ]]; then
                report 'Would replace' "${paths[$key]}"
            else
                report 'Would install' "${paths[$key]}"
            fi
        done
        if [[ ! -e $settings ]]; then report 'Would create' "$settings"
        elif stock_settings; then report 'Would update stock settings' "$settings"
        else report 'Would keep' "$settings"; fi
        if [[ -e $history_db ]]; then report 'Would keep' "$history_db"; fi
        exit 0
    fi

    apply_install
}

# The final call keeps a partial pipe from starting an installation. Local
# tooling can source the shared validation functions without running main.
if [[ -z ${BASH_SOURCE[0]:-} || ${BASH_SOURCE[0]} == "$0" ]]; then
    main "$@"
fi
