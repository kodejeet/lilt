#!/usr/bin/env bash
# Install only inside disposable containers. No host package-manager writes.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
format=${1:?Usage: scripts/test-packages.sh deb|rpm|arch}
out="${LILT_PACKAGE_OUT:-$PWD/target/packages/$format}"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
case "$format" in
    deb)
        image=debian:trixie
        ./scripts/package.sh --deb --tarball --out "$work"
        cp "$work"/*.deb "$out/" ;;
    rpm)
        image=fedora:45 ;;
    arch)
        image=${LILT_ARCH_IMAGE:-archlinux:latest}
        ./scripts/package.sh --source-tar --out "$work" ;;
    *) echo "Unknown package format: $format" >&2; exit 2 ;;
esac
docker run --rm -i --cpus 3 --memory 4g -v "$PWD:/repo:ro" -v "$work:/artifacts:ro" -v "$out:/out" \
    "$image" bash -eu -o pipefail -s "$format" <<'CONTAINER'
export HOME=/tmp/home
mkdir -p "$HOME"
cd /tmp
case "$1" in
    deb)
        apt-get update -qq
        apt-get install -y --no-install-recommends binutils libxkbcommon0 libsqlite3-0 >/dev/null
        tar -xzf /artifacts/*-linux-*.tar.gz
        (
            cd lilt-*-linux-*
            ./install.sh --prefix "/tmp/space prefix" --with-service --with-autostart
            "/tmp/space prefix/bin/lilt-ui" --help
            icon="/tmp/space prefix/share/icons/hicolor/128x128/apps/local.lilt.Launcher.png"
            test -s "$icon"
            ./uninstall.sh --prefix "/tmp/space prefix"
            test ! -e "$icon"
        )
        dpkg -i /artifacts/*.deb
        dpkg-query -S /usr/bin/lilt
        remove=(dpkg --remove lilt) ;;
    rpm)
        dnf -y --setopt=install_weak_deps=False install rpm-build binutils libxkbcommon sqlite-libs gawk >/dev/null
        /repo/scripts/package.sh --rpm --out /tmp
        # Locally built test RPM has no distribution signature. Verify its digests.
        rpm --define "_pkgverify_level digest" -i /tmp/lilt-*.rpm
        rpm -qf /usr/bin/lilt
        cp /tmp/lilt-*.rpm /out/
        remove=(rpm -e lilt) ;;
    arch)
        pacman -Syu --noconfirm --needed base-devel rust libxkbcommon sqlite fontconfig ttf-dejavu glib2 >/dev/null
        useradd -m builder
        mkdir /tmp/build
        cd /tmp/build
        cp /artifacts/{PKGBUILD,.SRCINFO,lilt-*.tar.gz} .
        chown -R builder:builder .
        runuser -u builder -- env HOME=/home/builder makepkg --printsrcinfo > actual
        diff -u .SRCINFO actual
        runuser -u builder -- env HOME=/home/builder makepkg --clean
        pacman -U --noconfirm ./*.pkg.tar.zst
        pacman -Qo /usr/bin/lilt
        cp ./*.pkg.tar.zst /out/
        remove=(pacman -R --noconfirm lilt) ;;
esac
readelf -d /usr/bin/lilt-ui | grep -F '[libsqlite3.so.0]'
/usr/bin/lilt --help
/usr/bin/lilt-ui --help
grep -Fx 'Icon=local.lilt.Launcher' /usr/share/applications/local.lilt.Launcher.desktop
for src in /repo/packaging/icons/hicolor/*/apps/local.lilt.Launcher.png; do
    test -s "/usr/share/${src#/repo/packaging/}"
done
grep -Fx 'ExecStart=/usr/bin/lilt-ui --resident' /usr/lib/systemd/user/lilt.service
if /repo/install.sh --prefix /usr --source /repo/target/portable > /tmp/guard 2>&1; then
    echo 'Installer overwrote a package-owned binary' >&2
    exit 1
fi
grep -F 'owned by' /tmp/guard
"${remove[@]}"
for path in /usr/bin/lilt /usr/bin/lilt-ui /usr/share/applications/local.lilt.Launcher.desktop /usr/lib/systemd/user/lilt.service; do
    test ! -e "$path"
done
for src in /repo/packaging/icons/hicolor/*/apps/local.lilt.Launcher.png; do
    test ! -e "/usr/share/${src#/repo/packaging/}"
done
echo "$1 install, ownership refusal, startup and removal passed"
CONTAINER
