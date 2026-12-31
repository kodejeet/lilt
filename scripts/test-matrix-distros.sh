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
source scripts/matrix-common.sh
mkdir -p "$out_dir"
tsv="$out_dir/distros.tsv"

core_only=0
with_nix=0
with_silverblue=0
declare -a filter=()
while (( $# > 0 )); do
    case "$1" in
        --core) core_only=1 ;;
        --with-nix) with_nix=1 ;;
        --with-silverblue) with_silverblue=1 ;;
        -h|--help)
            echo "Usage: ./scripts/test-matrix-distros.sh [--core] [--with-nix] [--with-silverblue] [id ...]"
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

# Each invocation records one run. Never mix old rows with a filtered rerun.
printf 'id\tlabel\timage\tstatus\tdetails\n' > "$tsv"

run_container_check() {
    local id=$1 label=$2 image=$3 pm=$4 kind=$5
    local log="$out_dir/distro-$id.log"
    local src_dir=$portable limit=240
    local mount_path=/portable
    if [[ $kind == musl ]]; then
        if [[ ! -x $musl/lilt || ! -x $musl/lilt-ui ]]; then
            record "$id" "$label" "$image" "BLOCKED" "Missing musl binaries in $musl"
            return 0
        fi
        src_dir=$musl
        mount_path=/musl
    fi

    # zypper refreshes remote repository metadata on every disposable run.
    [[ $pm != zypper ]] || limit=900
    if matrix_run "$log" distros "$id" timeout "$limit" docker run --rm -i \
        -v "$PWD:/work:ro" \
        -v "$src_dir:$mount_path:ro" \
        "$image" sh -s "$pm" "$mount_path" "$kind" <<'CONTAINER'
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
        # Leap includes large non-OSS, codec and update channels. Use only the
        # signed base repository for this minimum-runtime check.
        if [ -f /etc/zypp/repos.d/repo-oss.repo ]; then
            # Avoid redirecting each package to a different regional mirror.
            sed -i 's|^baseurl=http://download.opensuse.org/distribution/leap/|baseurl=https://downloadcontent.opensuse.org/distribution/leap/|' /etc/zypp/repos.d/repo-oss.repo
            zypper --non-interactive --gpg-auto-import-keys refresh repo-oss >/dev/null
            set -- --repo repo-oss
        else
            zypper --non-interactive --gpg-auto-import-keys refresh >/dev/null
            set --
        fi
        zypper --non-interactive --no-refresh install "$@" --no-recommends bash coreutils binutils libxkbcommon0 xkeyboard-config fontconfig dejavu-fonts >/dev/null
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
        echo "Gentoo UI library found"
    else
        "$src/lilt" --help
        echo "DISTRO_RESULT=PASS_DISPATCHER_NO_XKB"
        exit 0
    fi
fi

HOME=/tmp/home ./install.sh --prefix /tmp/home/.local --source "$src" --with-autostart
HOME=/tmp/home ./install.sh --prefix /tmp/home/.local --source "$src" --with-autostart
/tmp/home/.local/bin/lilt --help
/tmp/home/.local/bin/lilt-ui --help
test -f /tmp/home/.config/autostart/local.lilt.Launcher.desktop
HOME=/tmp/home ./install.sh --rollback --prefix /tmp/home/.local
/tmp/home/.local/bin/lilt-ui --help
HOME=/tmp/home ./uninstall.sh --prefix /tmp/home/.local
test ! -e /tmp/home/.local/bin/lilt
test ! -e /tmp/home/.local/bin/lilt-ui
test ! -e /tmp/home/.config/autostart/local.lilt.Launcher.desktop
echo "LIFECYCLE=PASS"
echo "DISTRO_RESULT=PASS_FULL"
CONTAINER
    then
        local libc svc res
        libc=$(awk -F':[[:space:]]+' '/^Libc:/ {print $2; exit}' "$log" || true)
        svc=$(awk -F':[[:space:]]+' '/^Service manager:/ {print $2; exit}' "$log" || true)
        res=$(awk -F= '/^DISTRO_RESULT=/ {print $2; exit}' "$log" || true)
        if [[ $res == PASS_DISPATCHER_NO_XKB ]]; then
            record "$id" "$label" "$image" "PARTIAL" "libc=${libc:-unknown}; service=${svc:-unknown}; dispatcher loaded; libxkbcommon.so.0 absent in minimal stage3"
        elif [[ $res != PASS_FULL ]]; then
            record "$id" "$label" "$image" "FAIL" "No completion marker in $log"
        else
            record "$id" "$label" "$image" "PASS" "libc=${libc:-unknown}; service=${svc:-unknown}; install/upgrade/autostart/help/rollback/uninstall verified"
        fi
    else
        record "$id" "$label" "$image" "FAIL" "See $log"
    fi
}

specs=(
    "opensuse-leap|openSUSE Leap 15.6|opensuse/leap:15.6|zypper|glibc"
    "opensuse-tumbleweed|openSUSE Tumbleweed|opensuse/tumbleweed:latest|zypper|glibc"
    "ubuntu-22.04|Ubuntu 22.04|ubuntu:22.04|apt|glibc"
    "ubuntu-24.04|Ubuntu 24.04|ubuntu:24.04|apt|glibc"
    "ubuntu-26.04|Ubuntu 26.04|ubuntu:26.04|apt|glibc"
    "debian-12|Debian 12 (bookworm)|debian:12|apt|glibc"
    "debian-13|Debian 13 (trixie)|debian:trixie|apt|glibc"
    "fedora|Fedora 45|fedora:45|dnf|glibc"
    "arch|Arch Linux|archlinux:latest|pacman|glibc"
    "rocky-9|Rocky Linux 9|rockylinux/rockylinux:9|dnf|glibc"
    "alma-9|AlmaLinux 9|almalinux:9|dnf|glibc"
    "linux-mint-22|Linux Mint 22|linuxmintd/mint22-amd64:latest|apt|glibc"
    "alpine|Alpine Linux (musl)|alpine:latest|apk|musl"
    "void-glibc|Void Linux (glibc)|ghcr.io/void-linux/void-glibc:latest|xbps|glibc"
    "void-musl|Void Linux (musl)|ghcr.io/void-linux/void-musl:latest|xbps|musl"
    "gentoo|Gentoo (stage3)|gentoo/stage3:latest|gentoo|glibc"
)

# Keep downloads sequential by default. Each job writes a distinct log and
# appends a single short TSV record. Wait for every job before optional probes.
jobs=${LILT_MATRIX_JOBS:-1}
[[ $jobs =~ ^[1-4]$ ]] || { echo "LILT_MATRIX_JOBS must be 1 to 4" >&2; exit 2; }
running=0
for spec in "${specs[@]}"; do
    IFS='|' read -r id label image pm kind <<< "$spec"
    want "$id" || continue
    if (( core_only )) && [[ $id == gentoo ]]; then continue; fi
    run_container_check "$id" "$label" "$image" "$pm" "$kind" &
    running=$((running + 1))
    if (( running >= jobs )); then
        wait -n
        running=$((running - 1))
    fi
done
while (( running )); do wait -n; running=$((running - 1)); done
if (( core_only )); then exit 0; fi

if want "pop-os"; then
    record "pop-os" "Pop!_OS" "none" "DERIVED" "No official Docker Hub image; Ubuntu-based, covered via Ubuntu 22.04/24.04/26.04"
fi
if want "endeavouros"; then
    record "endeavouros" "EndeavourOS" "none" "DERIVED" "No official Docker Hub image; Arch-based, covered via Arch Linux"
fi

if want "fedora-silverblue"; then
    log="$out_dir/distro-fedora-silverblue.log"
    if (( with_silverblue )); then
        if matrix_run "$log" distros fedora-silverblue timeout 300 docker run --rm -i -v "$PWD:/work:ro" -v "$portable:/portable:ro" \
            quay.io/fedora-ostree-desktops/silverblue:41 bash -eu -s <<'SB'
mkdir -p /tmp/pkg /tmp/home
cp -a /work/install.sh /work/uninstall.sh /work/scripts /work/packaging /tmp/pkg/
cd /tmp/pkg
dnf install -y binutils libxkbcommon >/dev/null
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
        if matrix_run "$log" distros fedora-silverblue timeout 60 docker run --rm -i -v "$PWD:/work:ro" -v "$portable:/portable:ro" \
            fedora:45 bash -eu -s <<'SBSIM'
touch /run/ostree-booted
mkdir -p /tmp/pkg /tmp/home
cp -a /work/install.sh /work/uninstall.sh /work/scripts /work/packaging /tmp/pkg/
cd /tmp/pkg
HOME=/tmp/home ./install.sh --check --prefix /tmp/home/.local | tee /tmp/out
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
        if matrix_run "$log" distros nixos timeout 1200 docker run --rm -v "$PWD:/src:ro" nixos/nix:latest bash -eu -c '
mkdir /tmp/lilt
cd /tmp/lilt
cp -a /src/{.cargo,Cargo.*,build.rs,flake.*,src,scripts,packaging,tests,examples,*.sh,*.md,LICENSE} .
out=$(nix --extra-experimental-features "nix-command flakes" build -L .#lilt --no-update-lock-file --no-link --print-out-paths)
test -f "$out/share/doc/lilt/autostart.desktop.example"
test -f "$out/share/applications/local.lilt.Launcher.desktop"
test -s "$out/share/icons/hicolor/128x128/apps/local.lilt.Launcher.png"
grep -Fx "ExecStart=$out/bin/lilt-ui --resident" "$out/lib/systemd/user/lilt.service"
"$out/bin/lilt" --help
"$out/bin/lilt-ui" --help
source ./install.sh
dry_run=0
install_nix_profile
"$HOME/.nix-profile/bin/lilt" --version
nix --extra-experimental-features "nix-command flakes" profile list
nix --extra-experimental-features "nix-command flakes" profile remove lilt
test ! -e "$HOME/.nix-profile/bin/lilt"
echo "DISTRO_RESULT=PASS_FULL"
'; then
            record "nixos" "NixOS" "nixos/nix:latest" "PASS" "nix build .#lilt (checkPhase, installPhase, autostart.desktop.example, --help) verified"
        else
            record "nixos" "NixOS" "nixos/nix:latest" "FAIL" "See $log"
        fi
    else
        echo "DISTRO_RESULT=SKIPPED_USE_WITH_NIX" > "$log"
        record "nixos" "NixOS" "nixos/nix:latest" "SKIPPED" "Pass --with-nix to run nix flake build inside nixos/nix"
    fi
fi
