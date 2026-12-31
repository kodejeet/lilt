#!/usr/bin/env bash
# Reproducible packaging builder for Lilt. Uses shared metadata from
# packaging/metadata.sh and never publishes or modifies system state.
set -euo pipefail
export LC_ALL=C
cd -- "$(dirname -- "$0")/.."

source packaging/metadata.sh

out_dir="$PWD/target/dist"
bin_dir="$PWD/target/portable"
system_dir="$PWD/target/system"
arch=$(lilt_normalize_arch "$(uname -m)")
do_tarball=0
do_deb=0
do_rpm=0
do_source_tar=0
do_checksums=0
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 1700000000)}
export SOURCE_DATE_EPOCH

usage() {
    cat <<'EOF'
Usage: ./scripts/package.sh [OPTIONS]
  --all           Build portable tarball, source tarball, .deb, .rpm (if rpmbuild present), and SHA256SUMS
  --tarball       Build reproducible portable binary tarball (.tar.gz)
  --source-tar    Build source tarball and matching checksum-pinned Arch recipes
  --deb           Build Debian/Ubuntu .deb package (requires dpkg-deb)
  --rpm           Build Fedora/RHEL/openSUSE .rpm package (requires rpmbuild)
  --checksums     Generate SHA256SUMS for artifacts in --out
  --bin-dir DIR   Bundled SQLite binaries for the tarball (default: target/portable)
  --system-bin-dir DIR  Shared SQLite binaries for deb/rpm (default: target/system)
  --out DIR       Output directory (default: target/dist)
  --arch ARCH     Target architecture label (default: host uname -m)
  --version VER   Override version from Cargo.toml
  --release REL   Override package release number (default: 1)
EOF
}

if (( $# == 0 )); then
    do_tarball=1
    do_deb=1
    do_source_tar=1
    do_checksums=1
fi

while (( $# > 0 )); do
    case "$1" in
        --all) do_tarball=1; do_source_tar=1; do_deb=1; do_rpm=1; do_checksums=1 ;;
        --tarball) do_tarball=1 ;;
        --source-tar) do_source_tar=1 ;;
        --deb) do_deb=1 ;;
        --rpm) do_rpm=1 ;;
        --checksums) do_checksums=1 ;;
        --bin-dir) bin_dir=$2; shift ;;
        --system-bin-dir) system_dir=$2; shift ;;
        --out) out_dir=$2; shift ;;
        --arch) arch=$(lilt_normalize_arch "$2"); shift ;;
        --version) LILT_VERSION=$2; shift ;;
        --release) LILT_RELEASE=$2; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

if [[ ! $LILT_VERSION =~ ^[0-9][0-9a-zA-Z.+_]*$ || ! $LILT_RELEASE =~ ^[0-9]+$ ]]; then
    echo "Invalid package version or release" >&2
    exit 2
fi
mkdir -p -- "$out_dir"
work=$(mktemp -d "${TMPDIR:-/tmp}/lilt-pkg.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

require_bins() {
    local linkage=$1 dynamic
    if [[ ! -x "$bin_dir/lilt" || ! -x "$bin_dir/lilt-ui" ]]; then
        echo "Missing binaries in $bin_dir (expected executable lilt and lilt-ui)" >&2
        exit 1
    fi
    dynamic=$(LC_ALL=C readelf -d "$bin_dir/lilt-ui")
    if [[ $linkage == shared ]]; then
        [[ $dynamic == *'[libsqlite3.so.0]'* ]] || {
            echo "Expected system SQLite in $bin_dir. Build with LIBSQLITE3_SYS_USE_PKG_CONFIG=1." >&2
            exit 1
        }
    elif [[ $dynamic == *libsqlite3.so* ]]; then
        echo "Portable downloads require bundled SQLite." >&2
        exit 1
    fi
}

build_tarball() {
    require_bins bundled
    local stem="${LILT_NAME}-${LILT_VERSION}-linux-${arch}"
    local stage="$work/$stem"
    local archive="$out_dir/${stem}.tar.gz"
    mkdir -p -- "$stage/bin" "$stage/scripts" "$stage/packaging/autostart" "$stage/packaging/init"
    install -m 0755 -- "$bin_dir/lilt" "$stage/bin/lilt"
    install -m 0755 -- "$bin_dir/lilt-ui" "$stage/bin/lilt-ui"
    install -m 0755 -- install.sh "$stage/install.sh"
    install -m 0755 -- uninstall.sh "$stage/uninstall.sh"
    install -m 0644 -- scripts/paths.sh "$stage/scripts/paths.sh"
    install -m 0644 -- packaging/metadata.sh "$stage/packaging/metadata.sh"
    cp -R -- packaging/icons "$stage/packaging/"
    install -m 0644 -- packaging/local.lilt.Launcher.desktop "$stage/packaging/local.lilt.Launcher.desktop"
    install -m 0644 -- packaging/autostart/local.lilt.Launcher.desktop "$stage/packaging/autostart/local.lilt.Launcher.desktop"
    install -m 0644 -- packaging/init/README.md "$stage/packaging/init/README.md"
    install -m 0644 -- packaging/config "$stage/packaging/config"
    install -m 0644 -- packaging/lilt.service "$stage/packaging/lilt.service"
    install -m 0644 -- README.md "$stage/README.md"
    install -m 0644 -- LICENSE "$stage/LICENSE"
    install -m 0644 -- THIRD_PARTY_NOTICES.md "$stage/THIRD_PARTY_NOTICES.md"

    tar --sort=name \
        --mtime="@$SOURCE_DATE_EPOCH" \
        --owner=0 --group=0 --numeric-owner \
        -C "$work" -cf - "$stem" | gzip -n -9 > "$archive"
    echo "Built tarball: $archive"
}

build_source_tarball() {
    local stem="${LILT_NAME}-${LILT_VERSION}"
    local archive="$out_dir/${stem}.tar.gz"
    if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        echo "Source tarball requires a git checkout" >&2
        exit 1
    fi
    git archive --format=tar --prefix="${stem}/" HEAD | gzip -n -9 > "$archive"
    # Hash outside the archive to avoid a self-referential checksum.
    local digest recipe
    digest=$(sha256sum < "$archive")
    for recipe in PKGBUILD .SRCINFO; do
        sed -e "s/@SOURCE_SHA256@/${digest%% *}/g" \
            -e "s/@VERSION@/$LILT_VERSION/g" -e "s/@RELEASE@/$LILT_RELEASE/g" \
            "packaging/arch/$recipe.in" > "$out_dir/$recipe"
    done
    echo "Built source tarball and Arch recipes: $archive"
}

build_deb() {
    local bin_dir=$system_dir
    require_bins shared
    command -v dpkg-deb >/dev/null || { echo "Missing dpkg-deb" >&2; exit 2; }
    local deb_arch
    deb_arch=$(lilt_deb_arch "$arch")
    local stem="${LILT_NAME}_${LILT_VERSION}-${LILT_RELEASE}_${deb_arch}"
    local stage="$work/$stem"
    local installed_kb

    mkdir -p -- \
        "$stage/DEBIAN" \
        "$stage/usr/bin" \
        "$stage/usr/share/applications" \
        "$stage/usr/lib/systemd/user" \
        "$stage/usr/share/doc/${LILT_NAME}"

    install -m 0755 -- "$bin_dir/lilt" "$stage/usr/bin/lilt"
    install -m 0755 -- "$bin_dir/lilt-ui" "$stage/usr/bin/lilt-ui"
    install -m 0644 -- packaging/local.lilt.Launcher.desktop \
        "$stage/usr/share/applications/${LILT_APP_ID}.desktop"
    cp -R -- packaging/icons "$stage/usr/share/"
    lilt_render_service_unit packaging/lilt.service /usr/bin/lilt-ui \
        > "$stage/usr/lib/systemd/user/lilt.service"
    chmod 0644 "$stage/usr/lib/systemd/user/lilt.service"
    install -m 0644 -- packaging/config "$stage/usr/share/doc/${LILT_NAME}/config.example"
    install -m 0644 -- README.md "$stage/usr/share/doc/${LILT_NAME}/README.md"
    install -m 0644 -- LICENSE "$stage/usr/share/doc/${LILT_NAME}/copyright"
    install -m 0644 -- THIRD_PARTY_NOTICES.md "$stage/usr/share/doc/${LILT_NAME}/THIRD_PARTY_NOTICES.md"

    installed_kb=$(du -sk --apparent-size "$stage/usr" | cut -f1)
    cat > "$stage/DEBIAN/control" <<EOF
Package: ${LILT_NAME}
Version: ${LILT_VERSION}-${LILT_RELEASE}
Section: utils
Priority: optional
Architecture: ${deb_arch}
Installed-Size: ${installed_kb}
Maintainer: ${LILT_MAINTAINER}
Homepage: ${LILT_HOMEPAGE}
Depends: ${LILT_DEB_DEPENDS}
Recommends: ${LILT_DEB_RECOMMENDS}
Description: ${LILT_SUMMARY}
 ${LILT_DESCRIPTION}
EOF
    chmod 0644 "$stage/DEBIAN/control"

    # Clamp file mtimes for reproducibility before invoking dpkg-deb.
    find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
    local deb="$out_dir/${stem}.deb"
    dpkg-deb --root-owner-group --build "$stage" "$deb" >/dev/null
    echo "Built deb: $deb"
}

build_rpm() {
    local bin_dir=$system_dir
    require_bins shared
    if ! command -v rpmbuild >/dev/null; then
        echo "Missing rpmbuild (install rpm/rpm-build or run inside a Fedora/openSUSE container)" >&2
        exit 2
    fi
    local rpm_arch
    rpm_arch=$(lilt_rpm_arch "$arch")
    local top="$work/rpmbuild"
    mkdir -p -- "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
    cp -- "$bin_dir/lilt" "$bin_dir/lilt-ui" \
        packaging/local.lilt.Launcher.desktop packaging/lilt.service packaging/config \
        README.md LICENSE THIRD_PARTY_NOTICES.md "$top/SOURCES/"
    tar -C packaging/icons -cf "$top/SOURCES/lilt-icons.tar" hicolor
    cp -- packaging/rpm/lilt.spec "$top/SPECS/lilt.spec"
    rpmbuild --define "_topdir $top" \
        --define "lilt_prebuilt 1" \
        --define "lilt_version ${LILT_VERSION}" \
        --define "lilt_release ${LILT_RELEASE}" \
        --define "_binary_payload w9.gzdio" \
        --define "clamp_mtime_to_source_date_epoch 1" \
        --define "use_source_date_epoch_as_buildtime 1" \
        --target "$rpm_arch" \
        -bb "$top/SPECS/lilt.spec" >/dev/null
    local built
    built=$(find "$top/RPMS" -name '*.rpm' -print -quit)
    if [[ -z $built ]]; then
        echo "rpmbuild produced no RPM artifact" >&2
        exit 1
    fi
    local dest="$out_dir/$(basename -- "$built")"
    cp -- "$built" "$dest"
    echo "Built rpm: $dest"
}

build_checksums() {
    local files=()
    while IFS= read -r -d '' f; do
        files+=("$(basename -- "$f")")
    done < <(find "$out_dir" -maxdepth 1 -type f ! -name 'SHA256SUMS' -print0 | sort -z)
    if (( ${#files[@]} == 0 )); then
        echo "No artifacts in $out_dir to checksum" >&2
        exit 1
    fi
    (cd -- "$out_dir" && sha256sum -- "${files[@]}" > SHA256SUMS)
    echo "Wrote checksums: $out_dir/SHA256SUMS"
}

(( do_source_tar )) && build_source_tarball
(( do_tarball )) && build_tarball
(( do_deb )) && build_deb
(( do_rpm )) && build_rpm
if (( do_checksums )); then build_checksums; fi
