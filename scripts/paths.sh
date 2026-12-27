# Shared installation path resolution, host detection, ownership checks, and
# rollback helpers. Sourced only from install.sh and uninstall.sh.
: "${HOME:?HOME is required}"

prefix_explicit=${LILT_PREFIX_EXPLICIT:-0}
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
settings=$config/lilt/config
history_db=$state/lilt/history.sqlite3
unit=$unit_dir/lilt.service
autostart_file=$config/autostart/local.lilt.Launcher.desktop
backup_dir=$state/lilt/install-backup

validate_paths() {
    local path
    if [[ $backup_dir != /* || -L $backup_dir || ( -e $backup_dir && ! -d $backup_dir ) ]]; then
        printf 'Refusing unsafe backup directory: %s\n' "$backup_dir" >&2
        exit 1
    fi
    for path in "$binary" "$ui_binary" "$desktop" "$settings" "$unit" "$autostart_file"; do
        if [[ $path != /* || $path =~ [[:cntrl:]] || -L $path || ( -e $path && ! -f $path ) ]]; then
            printf 'Refusing unsafe path: %s\n' "$path" >&2
            exit 1
        fi
    done
}

# Refuse to overwrite or remove files owned by a system package manager.
check_package_owner() {
    local path
    for path in "$binary" "$ui_binary" "$desktop" "$unit" "$autostart_file"; do
        [[ -e $path ]] || continue
        if command -v dpkg >/dev/null 2>&1 && dpkg -S -- "$path" >/dev/null 2>&1; then
            printf 'Refusing to modify %s: owned by a dpkg package. Use apt/dpkg to upgrade or remove it.\n' "$path" >&2
            exit 1
        fi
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

# The generated desktop entry records both installed binaries' digests. Do
# not replace or remove unrelated programs sharing the short names.
check_ownership() {
    check_package_owner
    local dispatcher_hash= ui_hash= digest
    if [[ -f $desktop ]]; then
        dispatcher_hash=$(sed -n 's/^X-Lilt-SHA256=//p' "$desktop")
        ui_hash=$(sed -n 's/^X-Lilt-UI-SHA256=//p' "$desktop")
        if [[ ! $dispatcher_hash =~ ^[0-9a-f]{64}$ || ! $ui_hash =~ ^[0-9a-f]{64}$ ]] ||
           ! matches_rendered "$desktop" render_desktop "$dispatcher_hash" "$ui_hash"; then
            echo "Unmanaged or modified desktop entry: $desktop" >&2
            exit 1
        fi
    fi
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

detect_host_arch() {
    case "$(uname -m)" in
        x86_64|amd64) echo "x86_64" ;;
        aarch64|arm64) echo "aarch64" ;;
        *) uname -m ;;
    esac
}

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
detect_libc() {
    local out="" first=""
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
        if [[ $first =~ ([0-9]+\.[0-9]+) ]]; then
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
        echo "$file: packed relocations (DT_RELR) are not portable. Rebuild Lilt." >&2
        return 1
    fi
    case "$host_arch" in
        x86_64) [[ $info =~ Machine:[[:space:]]+Advanced[[:space:]]Micro[[:space:]]Devices[[:space:]]X86-64 ]] ;;
        aarch64) [[ $info =~ Machine:[[:space:]]+AArch64 ]] ;;
        *) false ;;
    esac || { echo "$file: missing or incompatible ELF machine for $host_arch." >&2; return 1; }

    if [[ $libc_impl == musl && $info == *"Requesting program interpreter: /"*ld-musl-*.so.1\]* &&
          $info == *"Shared library: [libc.musl-"* && $info != *GLIBC_* ]]; then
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

has_libxkbcommon() {
    if command -v ldconfig >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep -q 'libxkbcommon\.so\.0'; then
        return 0
    fi
    local p
    for p in /usr/lib/libxkbcommon.so.0 /usr/lib64/libxkbcommon.so.0 \
             /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0 \
             /usr/lib/aarch64-linux-gnu/libxkbcommon.so.0 \
             /lib/x86_64-linux-gnu/libxkbcommon.so.0; do
        [[ -e $p ]] && return 0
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

report_environment() {
    local host_arch libc_info libc_impl libc_ver family svc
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
    printf 'Systemd unit:    %s\n' "$unit"
    printf 'Autostart entry: %s\n' "$autostart_file"
    printf 'User config:     %s\n' "$settings"
    printf 'Launch history:  %s\n' "$history_db"

    has_libxkbcommon || missing_req+=("libxkbcommon.so.0")
    command -v gio >/dev/null 2>&1 || missing_opt+=("gio")
    command -v gdbus >/dev/null 2>&1 || missing_opt+=("gdbus")
    command -v fc-match >/dev/null 2>&1 || missing_opt+=("fc-match")
    command -v rsvg-convert >/dev/null 2>&1 || missing_opt+=("rsvg-convert")
    if (( ${#missing_req[@]} > 0 )); then
        printf 'Missing required runtime libraries: %s\n' "${missing_req[*]}" >&2
        printf 'Hint: %s\n' "$(hint_for_family "$family")" >&2
    fi
    if (( ${#missing_opt[@]} > 0 )); then
        printf 'Missing optional helpers: %s\n' "${missing_opt[*]}" >&2
    fi
}

render_desktop() {
    local line
    while IFS= read -r line; do
        if [[ $line == Exec=* ]]; then printf 'Exec="%s"\n' "$binary"
        else printf '%s\n' "$line"; fi
    done < packaging/local.lilt.Launcher.desktop
    printf 'X-Lilt-SHA256=%s\nX-Lilt-UI-SHA256=%s\n' "$1" "$2"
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
    local line
    while IFS= read -r line; do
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
    if (( $2 )) && [[ -f $autostart_file ]] && ! matches_rendered "$autostart_file" render_autostart; then
        echo "Modified autostart entry: $autostart_file. Back up and move the edited file before continuing." >&2
        exit 1
    fi
}

check_unit_inactive() {
    if [[ -L $config/systemd/user/graphical-session.target.wants/lilt.service ]] ||
       { command -v systemctl >/dev/null 2>&1 &&
         { systemctl --user is-active --quiet lilt.service || systemctl --user is-enabled --quiet lilt.service; }; }; then
        echo "First run: systemctl --user disable --now lilt.service" >&2
        exit 1
    fi
}
