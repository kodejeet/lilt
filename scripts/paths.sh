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
    for path in "$binary" "$ui_binary" "$desktop" "$settings" "$unit" "$autostart_file"; do
        if [[ $path != /* || -L $path || ( -e $path && ! -f $path ) ]]; then
            printf 'Refusing unsafe path: %s\n' "$path" >&2
            exit 1
        fi
    done
}

# Compare installed files by digest so the scripts only require sha256sum
# (already needed for ownership checks), not diffutils' cmp.
same_contents() {
    [[ $(sha256sum < "$1") == "$(sha256sum < "$2")" ]]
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
    if [[ -f $desktop ]]; then
        grep -Eq '^X-Lilt-SHA256=[0-9a-f]{64}$' "$desktop" || {
            echo "Unmanaged desktop file: $desktop" >&2
            exit 1
        }
        if [[ -f $ui_binary ]]; then
            grep -Eq '^X-Lilt-UI-SHA256=[0-9a-f]{64}$' "$desktop" || {
                echo "Unmanaged or modified UI binary: $ui_binary" >&2
                exit 1
            }
        fi
    fi
    if [[ -f $binary ]]; then
        local digest expected
        digest=$(sha256sum < "$binary")
        expected=$(sed -n 's/^X-Lilt-SHA256=//p' "$desktop" 2>/dev/null || true)
        if [[ -z $expected || ${digest%% *} != "$expected" ]]; then
            echo "Unmanaged or modified binary: $binary" >&2
            exit 1
        fi
    fi
    if [[ -f $ui_binary ]]; then
        local ui_digest ui_expected
        ui_digest=$(sha256sum < "$ui_binary")
        ui_expected=$(sed -n 's/^X-Lilt-UI-SHA256=//p' "$desktop" 2>/dev/null || true)
        if [[ -z $ui_expected || ${ui_digest%% *} != "$ui_expected" ]]; then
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
    local a=$1 b=$2
    local a1=${a%%.*} a2=${a#*.}
    local b1=${b%%.*} b2=${b#*.}
    a2=${a2%%.*}
    b2=${b2%%.*}
    [[ $a1 =~ ^[0-9]+$ && $a2 =~ ^[0-9]+$ && $b1 =~ ^[0-9]+$ && $b2 =~ ^[0-9]+$ ]] || return 0
    (( a1 < b1 || (a1 == b1 && a2 <= b2) ))
}

elf_arch() {
    local file=$1
    command -v readelf >/dev/null 2>&1 || return 0
    local hdr line
    hdr=$(readelf -h "$file" 2>/dev/null || true)
    [[ -n $hdr ]] || return 0
    while IFS= read -r line; do
        if [[ $line == *Machine:* ]]; then
            if [[ $line == *X86-64* ]]; then
                echo "x86_64"
            elif [[ $line == *AArch64* ]]; then
                echo "aarch64"
            else
                line=${line#*Machine:}
                line=${line#"${line%%[![:space:]]*}"}
                echo "${line%%[[:space:]]*}"
            fi
            return 0
        fi
    done <<< "$hdr"
}

elf_max_glibc() {
    local file=$1
    command -v readelf >/dev/null 2>&1 || return 0
    local info line word v p1 p2 m1=0 m2=0 seen=0
    info=$(readelf --version-info --wide "$file" 2>/dev/null || true)
    [[ -n $info ]] || return 0
    while IFS= read -r line; do
        [[ $line == *"Name: GLIBC_"* ]] || continue
        for word in $line; do
            [[ $word =~ ^GLIBC_([0-9]+)\.([0-9]+) ]] || continue
            p1=${BASH_REMATCH[1]}
            p2=${BASH_REMATCH[2]}
            if (( !seen || p1 > m1 || (p1 == m1 && p2 > m2) )); then
                m1=$p1; m2=$p2; seen=1
            fi
        done
    done <<< "$info"
    (( seen )) && echo "$m1.$m2" || true
}

binary_compatible() {
    local file=$1
    local host_arch=$2
    local libc_impl=$3
    local libc_ver=$4
    local b_arch b_glibc
    b_arch=$(elf_arch "$file")
    if [[ -n $b_arch && $b_arch != "$host_arch" ]]; then
        return 1
    fi
    b_glibc=$(elf_max_glibc "$file")
    if [[ $libc_impl == musl && -n $b_glibc ]]; then
        return 1
    fi
    if [[ $libc_impl == glibc && $libc_ver != unknown && -n $b_glibc ]]; then
        version_le "$b_glibc" "$libc_ver" || return 1
    fi
    return 0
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

render_unit() {
    local template=$1
    local out=$2
    if [[ $ui_binary == "$HOME/.local/bin/lilt-ui" ]]; then
        cp -- "$template" "$out"
    else
        local line
        : > "$out"
        while IFS= read -r line || [[ -n $line ]]; do
            if [[ $line == ExecStart=* ]]; then
                printf 'ExecStart=%s --resident\n' "$ui_binary" >> "$out"
            else
                printf '%s\n' "$line" >> "$out"
            fi
        done < "$template"
    fi
}

render_autostart() {
    local template=$1
    local out=$2
    local line
    : > "$out"
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line == Exec=* ]]; then
            printf 'Exec="%s" --resident\n' "$ui_binary" >> "$out"
        else
            printf '%s\n' "$line" >> "$out"
        fi
    done < "$template"
}

save_backup() {
    local include_unit=$1
    local include_autostart=${2:-0}
    rm -rf -- "$backup_dir"
    mkdir -p -- "$backup_dir"
    local manifest="$backup_dir/manifest"
    : > "$manifest"
    local entry key path
    for entry in "binary:$binary" "ui_binary:$ui_binary" "desktop:$desktop"; do
        key=${entry%%:*}
        path=${entry#*:}
        if [[ -f $path ]]; then
            cp -p -- "$path" "$backup_dir/$key"
            printf '%s=%s\n' "$key" "$path" >> "$manifest"
        fi
    done
    if (( include_unit )) && [[ -f $unit ]]; then
        cp -p -- "$unit" "$backup_dir/unit"
        printf 'unit=%s\n' "$unit" >> "$manifest"
    fi
    if (( include_autostart )) && [[ -f $autostart_file ]]; then
        cp -p -- "$autostart_file" "$backup_dir/autostart"
        printf 'autostart=%s\n' "$autostart_file" >> "$manifest"
    fi
    printf 'include_unit=%d\n' "$include_unit" >> "$manifest"
    printf 'include_autostart=%d\n' "$include_autostart" >> "$manifest"
    printf 'settings_path=%s\n' "$settings" >> "$manifest"
}

restore_backup() {
    local manifest="$backup_dir/manifest"
    if [[ ! -f $manifest ]]; then
        echo "No installation backup found at $backup_dir" >&2
        return 1
    fi
    local restored=0 key target tmp
    local saw_binary=0 saw_ui=0 saw_desktop=0 saw_unit=0 saw_autostart=0 include_unit=0 include_autostart=0
    while IFS='=' read -r key target; do
        case "$key" in
            binary)
                mkdir -p -- "$(dirname -- "$target")"
                tmp=$(mktemp -- "$target.rollback.XXXXXX")
                cp -p -- "$backup_dir/binary" "$tmp"
                mv -fT -- "$tmp" "$target"
                saw_binary=1; restored=1
                ;;
            ui_binary)
                mkdir -p -- "$(dirname -- "$target")"
                tmp=$(mktemp -- "$target.rollback.XXXXXX")
                cp -p -- "$backup_dir/ui_binary" "$tmp"
                mv -fT -- "$tmp" "$target"
                saw_ui=1; restored=1
                ;;
            desktop)
                mkdir -p -- "$(dirname -- "$target")"
                tmp=$(mktemp -- "$target.rollback.XXXXXX")
                cp -p -- "$backup_dir/desktop" "$tmp"
                mv -fT -- "$tmp" "$target"
                saw_desktop=1; restored=1
                ;;
            unit)
                mkdir -p -- "$(dirname -- "$target")"
                tmp=$(mktemp -- "$target.rollback.XXXXXX")
                cp -p -- "$backup_dir/unit" "$tmp"
                mv -fT -- "$tmp" "$target"
                saw_unit=1; restored=1
                ;;
            autostart)
                mkdir -p -- "$(dirname -- "$target")"
                tmp=$(mktemp -- "$target.rollback.XXXXXX")
                cp -p -- "$backup_dir/autostart" "$tmp"
                mv -fT -- "$tmp" "$target"
                saw_autostart=1; restored=1
                ;;
            include_unit) include_unit=$target ;;
            include_autostart) include_autostart=$target ;;
        esac
    done < "$manifest"
    (( saw_binary )) || rm -f -- "$binary"
    (( saw_ui )) || rm -f -- "$ui_binary"
    (( saw_desktop )) || rm -f -- "$desktop"
    if (( include_unit )) && (( ! saw_unit )); then
        rm -f -- "$unit"
    fi
    if (( include_autostart )) && (( ! saw_autostart )); then
        rm -f -- "$autostart_file"
    fi
    if (( ! restored )); then
        echo "Backup manifest did not restore any files (fresh install rolled back)." >&2
    fi
    printf 'Rolled back installation; retained user config (%s) and history (%s).\n' "$settings" "$history_db"
}
