# Shared packaging metadata for Lilt. Sourced by scripts/package.sh,
# install.sh, and packaging verification tests. Keep values shell-safe.

lilt_repo_root() {
    local start=${1:-$(pwd)}
    (cd -- "$start" && pwd)
}

lilt_version_from_cargo() {
    local cargo_toml=$1
    awk -F'"' '/^version[[:space:]]*=[[:space:]]*"/ { print $2; exit }' "$cargo_toml"
}

LILT_NAME="lilt"
LILT_DISPLAY_NAME="Lilt"
LILT_APP_ID="local.lilt.Launcher"
LILT_RELEASE="${LILT_RELEASE:-1}"
LILT_LICENSE="MIT"
LILT_HOMEPAGE="https://kodejeet.github.io/lilt/"
LILT_MAINTAINER="kodejeet <kodejeet@users.noreply.github.com>"
LILT_SUMMARY="Lightweight native Rust application launcher for Wayland and X11"
LILT_DESCRIPTION="Lilt is an on-demand software-rendered application launcher written in Rust with native Wayland (Layer Shell and xdg-shell) and X11 backends, SQLite frecency history, and minimal runtime dependencies."
LILT_MIN_GLIBC="2.34"

# Per-family runtime dependency metadata (used only by package generators and
# diagnostic hints in install.sh; runtime behavior remains capability-driven).
LILT_DEB_DEPENDS="libc6 (>= 2.34), libxkbcommon0, libsqlite3-0 (>= 3.45.3)"
LILT_DEB_RECOMMENDS="libglib2.0-bin, fontconfig, fonts-dejavu-core | fonts-cantarell, librsvg2-bin, dbus, xdg-terminal-exec"
LILT_RPM_REQUIRES="libxkbcommon.so.0()(64bit) libsqlite3.so.0()(64bit)"
LILT_ARCH_DEPENDS="glibc libxkbcommon sqlite>=3.45.3"

if [[ -f Cargo.toml ]]; then
    LILT_VERSION=$(lilt_version_from_cargo Cargo.toml)
elif [[ -n ${LILT_CARGO_TOML:-} && -f $LILT_CARGO_TOML ]]; then
    LILT_VERSION=$(lilt_version_from_cargo "$LILT_CARGO_TOML")
else
    LILT_VERSION="${LILT_VERSION:-0.1.0}"
fi

# Map uname -m to common packaging architecture labels.
lilt_normalize_arch() {
    case "$1" in
        x86_64|amd64) echo "x86_64" ;;
        aarch64|arm64) echo "aarch64" ;;
        *) echo "$1" ;;
    esac
}

lilt_deb_arch() {
    case "$(lilt_normalize_arch "$1")" in
        x86_64) echo "amd64" ;;
        aarch64) echo "arm64" ;;
        *) echo "$1" ;;
    esac
}

lilt_rpm_arch() {
    case "$(lilt_normalize_arch "$1")" in
        x86_64) echo "x86_64" ;;
        aarch64) echo "aarch64" ;;
        *) echo "$1" ;;
    esac
}

# Render packaging/lilt.service with a concrete ExecStart binary path so
# system packages (/usr/bin/lilt-ui) and custom prefixes work cleanly.
lilt_render_service_unit() {
    local template=$1
    local exec_ui=$2
    local line
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line == ExecStart=* ]]; then
            printf 'ExecStart=%s --resident\n' "$exec_ui"
        else
            printf '%s\n' "$line"
        fi
    done < "$template"
}
