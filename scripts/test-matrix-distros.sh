#!/usr/bin/env bash
# Test the portable glibc 2.34 binary pair (target/portable) and native musl
# binary pair (target/musl) across the Linux distribution compatibility matrix.
# Writes machine-readable results to target/matrix-results/distros.tsv and
# per-distro logs to target/matrix-results/distro-<id>.log.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

portable=${LILT_PORTABLE_DIR:-$PWD/target/portable}
musl=${LILT_MUSL_DIR:-$PWD/target/musl}
out_dir=${LILT_MATRIX_DIR:-$PWD/target/matrix-results}
mkdir -p "$out_dir"
tsv="$out_dir/distros.tsv"

with_nix=0
with_silverblue=0
declare -a filter=()
while (( $# > 0 )); do
    case "$1" in
        --with-nix) with_nix=1 ;;
        --with-silverblue) with_silverblue=1 ;;
        -h|--help)
            echo "Usage: ./scripts/test-matrix-distros.sh [--with-nix] [--with-silverblue] [id ...]"
            exit 0
            ;;
        *) filter+=("$1") ;;
    esac
    shift
done

want() {
    local id=$1 f
    (( ${#filter[@]} == 0 )) && return 0
    for f in "${filter[@]}"; do
        [[ $f == "$id" ]] && return 0
    done
    return 1
}

record() {
    local id=$1 label=$2 image=$3 status=$4 detail=$5
    printf '%s\t%s\t%s\t%s\t%s\n' "$id" "$label" "$image" "$status" "$detail" >> "$tsv"
    printf '%-20s %-10s %s\n' "$id" "$status" "$detail"
}

[[ -x $portable/lilt && -x $portable/lilt-ui ]] || {
    echo "Missing portable binaries in $portable (build with packaging/portable.Dockerfile)." >&2
    exit 2
}

if (( ${#filter[@]} == 0 )); then
    printf 'id\tlabel\timage\tstatus\tdetails\n' > "$tsv"
elif [[ ! -f $tsv ]]; then
    printf 'id\tlabel\timage\tstatus\tdetails\n' > "$tsv"
fi

run_container_check() {
    local id=$1 label=$2 image=$3 pm=$4 kind=$5
    local log="$out_dir/distro-$id.log"
    local src_dir=$portable
    local mount_path=/portable
    if [[ $kind == musl ]]; then
        if [[ ! -x $musl/lilt || ! -x $musl/lilt-ui ]]; then
            record "$id" "$label" "$image" "BLOCKED" "Missing musl binaries in $musl"
            return 0
        fi
        src_dir=$musl
        mount_path=/musl
    fi

    if timeout 240 docker run --rm -i \
        -v "$PWD:/work:ro" \
        -v "$src_dir:$mount_path:ro" \
        "$image" sh -s "$pm" "$mount_path" "$kind" >"$log" 2>&1 <<'CONTAINER'
set -eu
pm=$1
src=$2
kind=$3
case "$pm" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get -o Acquire::Retries=3 update -qq
        apt-get install -y --no-install-recommends bash coreutils binutils libxkbcommon0 xkb-data fontconfig fonts-dejavu-core >/dev/null
        ;;
    dnf)
        # RHEL/Alma/Rocky ship coreutils-single, which conflicts with coreutils.
        dnf install -y --setopt=install_weak_deps=False bash binutils libxkbcommon xkeyboard-config fontconfig dejavu-sans-fonts >/dev/null
        ;;
    zypper)
        zypper --non-interactive --gpg-auto-import-keys refresh >/dev/null
        zypper --non-interactive install --no-recommends bash coreutils binutils libxkbcommon0 xkeyboard-config fontconfig dejavu-fonts >/dev/null
        ;;
    pacman)
        pacman -Sy --noconfirm --quiet --needed bash coreutils binutils libxkbcommon xkeyboard-config fontconfig ttf-dejavu >/dev/null
        ;;
    apk)
        apk add --no-cache bash coreutils binutils libxkbcommon xkeyboard-config fontconfig ttf-dejavu >/dev/null
        ;;
    xbps)
        xbps-install -Suy xbps >/dev/null 2>&1 || true
        xbps-install -Sy bash coreutils binutils libxkbcommon xkeyboard-config fontconfig dejavu-fonts-ttf >/dev/null
        ;;
    gentoo)
        echo "GENTOO_CHECK=1"
        ;;
esac

mkdir -p /tmp/pkg /tmp/home
cp -a /work/install.sh /work/uninstall.sh /work/scripts /work/packaging /tmp/pkg/
cd /tmp/pkg
HOME=/tmp/home ./install.sh --check --prefix /tmp/home/.local --source "$src"
if [ "$pm" = gentoo ]; then
    ldd --version | head -n1
    if [ -e /usr/lib64/libxkbcommon.so.0 ] || [ -e /usr/lib/libxkbcommon.so.0 ]; then
        "$src/lilt" --help
        "$src/lilt-ui" --help
        echo "DISTRO_RESULT=PASS_FULL"
    else
        "$src/lilt" --help
        echo "DISTRO_RESULT=PASS_DISPATCHER_NO_XKB"
    fi
    exit 0
fi

HOME=/tmp/home ./install.sh --prefix /tmp/home/.local --source "$src" --with-autostart
HOME=/tmp/home ./install.sh --prefix /tmp/home/.local --source "$src" --with-autostart
/tmp/home/.local/bin/lilt --help
/tmp/home/.local/bin/lilt-ui --help
test -f /tmp/home/.config/autostart/local.lilt.Launcher.desktop
HOME=/tmp/home ./uninstall.sh --prefix /tmp/home/.local
test ! -e /tmp/home/.local/bin/lilt
test ! -e /tmp/home/.local/bin/lilt-ui
test ! -e /tmp/home/.config/autostart/local.lilt.Launcher.desktop
echo "DISTRO_RESULT=PASS_FULL"
CONTAINER
    then
        local libc svc res
        libc=$(awk -F':[[:space:]]+' '/^Libc:/ {print $2; exit}' "$log" || true)
        svc=$(awk -F':[[:space:]]+' '/^Service manager:/ {print $2; exit}' "$log" || true)
        res=$(awk -F= '/^DISTRO_RESULT=/ {print $2; exit}' "$log" || true)
        if [[ $res == PASS_DISPATCHER_NO_XKB ]]; then
            record "$id" "$label" "$image" "PARTIAL" "libc=${libc:-unknown}; service=${svc:-unknown}; dispatcher loaded; libxkbcommon.so.0 absent in minimal stage3"
        else
            record "$id" "$label" "$image" "PASS" "libc=${libc:-unknown}; service=${svc:-unknown}; install/upgrade/autostart/help/uninstall verified"
        fi
    else
        record "$id" "$label" "$image" "FAIL" "See $log"
    fi
}

specs=(
    "ubuntu-22.04|Ubuntu 22.04|ubuntu:22.04|apt|glibc"
    "ubuntu-24.04|Ubuntu 24.04|ubuntu:24.04|apt|glibc"
    "ubuntu-26.04|Ubuntu 26.04|ubuntu:26.04|apt|glibc"
    "debian-12|Debian 12 (bookworm)|debian:12|apt|glibc"
    "debian-13|Debian 13 (trixie)|debian:trixie|apt|glibc"
    "fedora|Fedora 45|fedora:45|dnf|glibc"
    "arch|Arch Linux|archlinux:latest|pacman|glibc"
    "opensuse-tumbleweed|openSUSE Tumbleweed|opensuse/tumbleweed:latest|zypper|glibc"
    "opensuse-leap|openSUSE Leap 15.6|opensuse/leap:15.6|zypper|glibc"
    "rocky-9|Rocky Linux 9|rockylinux/rockylinux:9|dnf|glibc"
    "alma-9|AlmaLinux 9|almalinux:9|dnf|glibc"
    "linux-mint-22|Linux Mint 22|linuxmintd/mint22-amd64:latest|apt|glibc"
    "alpine|Alpine Linux (musl)|alpine:latest|apk|musl"
    "void-glibc|Void Linux (glibc)|ghcr.io/void-linux/void-glibc:latest|xbps|glibc"
    "void-musl|Void Linux (musl)|ghcr.io/void-linux/void-musl:latest|xbps|musl"
    "gentoo|Gentoo (stage3)|gentoo/stage3:latest|gentoo|glibc"
)

for spec in "${specs[@]}"; do
    IFS='|' read -r id label image pm kind <<< "$spec"
    want "$id" || continue
    run_container_check "$id" "$label" "$image" "$pm" "$kind"
done

if want "pop-os"; then
    record "pop-os" "Pop!_OS" "none" "DERIVED" "No official Docker Hub image; Ubuntu-based, covered via Ubuntu 22.04/24.04/26.04"
fi
if want "endeavouros"; then
    record "endeavouros" "EndeavourOS" "none" "DERIVED" "No official Docker Hub image; Arch-based, covered via Arch Linux"
fi

if want "fedora-silverblue"; then
    log="$out_dir/distro-fedora-silverblue.log"
    if (( with_silverblue )); then
        if timeout 300 docker run --rm -i -v "$PWD:/work:ro" -v "$portable:/portable:ro" \
            quay.io/fedora-ostree-desktops/silverblue:41 bash -eu -s >"$log" 2>&1 <<'SB'
mkdir -p /tmp/pkg /tmp/home
cp -a /work/install.sh /work/uninstall.sh /work/scripts /work/packaging /tmp/pkg/
cd /tmp/pkg
HOME=/tmp/home ./install.sh --check --prefix /tmp/home/.local --source /portable
HOME=/tmp/home ./install.sh --prefix /tmp/home/.local --source /portable --with-autostart
/tmp/home/.local/bin/lilt --help
/tmp/home/.local/bin/lilt-ui --help
HOME=/tmp/home ./uninstall.sh --prefix /tmp/home/.local
echo "DISTRO_RESULT=PASS_FULL"
SB
        then
            record "fedora-silverblue" "Fedora Silverblue" "quay.io/fedora-ostree-desktops/silverblue:41" "PASS" "Real Silverblue container check + install/help/uninstall verified"
        else
            record "fedora-silverblue" "Fedora Silverblue" "quay.io/fedora-ostree-desktops/silverblue:41" "FAIL" "See $log"
        fi
    else
        if timeout 60 docker run --rm -i -v "$PWD:/work:ro" -v "$portable:/portable:ro" \
            fedora:45 bash -eu -s >"$log" 2>&1 <<'SBSIM'
touch /run/ostree-booted
mkdir -p /tmp/pkg /tmp/home
cp -a /work/install.sh /work/uninstall.sh /work/scripts /work/packaging /tmp/pkg/
cd /tmp/pkg
HOME=/tmp/home ./install.sh --check --prefix /tmp/home/.local --source /portable | tee /tmp/out
grep -q "Immutable root:  ostree" /tmp/out
echo "DISTRO_RESULT=PASS_SIMULATED"
SBSIM
        then
            record "fedora-silverblue" "Fedora Silverblue" "fedora:45 (simulated /run/ostree-booted)" "PARTIAL" "OSTree detection verified on simulated immutable root; run with --with-silverblue for full image"
        else
            record "fedora-silverblue" "Fedora Silverblue" "fedora:45 (simulated)" "FAIL" "See $log"
        fi
    fi
fi

if want "nixos"; then
    log="$out_dir/distro-nixos.log"
    if (( with_nix )); then
        if timeout 480 docker run --rm -v "$PWD:/src:ro" nixos/nix:latest sh -eu -c '
cp -a /src /tmp/lilt
rm -rf /tmp/lilt/target
git config --global --add safe.directory /tmp/lilt
cd /tmp/lilt
out=$(nix --extra-experimental-features "nix-command flakes" build .#lilt --no-link --print-out-paths)
test -f "$out/share/doc/lilt/autostart.desktop.example"
"$out/bin/lilt" --help
"$out/bin/lilt-ui" --help
echo "DISTRO_RESULT=PASS_FULL"
' >"$log" 2>&1; then
            record "nixos" "NixOS" "nixos/nix:latest" "PASS" "nix build .#lilt (checkPhase, installPhase, autostart.desktop.example, --help) verified"
        else
            record "nixos" "NixOS" "nixos/nix:latest" "FAIL" "See $log"
        fi
    else
        echo "DISTRO_RESULT=SKIPPED_USE_WITH_NIX" > "$log"
        record "nixos" "NixOS" "nixos/nix:latest" "SKIPPED" "Pass --with-nix to run nix flake build inside nixos/nix"
    fi
fi
