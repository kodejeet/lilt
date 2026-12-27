#!/usr/bin/env bash
# Install the tested development snapshot without a checkout or a release tag.
# Keep the commit and archive digest in sync with kodejeet/homebrew-tap.
set -euo pipefail

main() {
    local commit=096fb4bfd1acc68b79d6f8a3df7699e0512944e6
    local digest=676b575f42c226dd81a6355c74e6a31b58802881746f6a1eab4047f7a1fc001f
    local url="https://github.com/kodejeet/lilt/archive/$commit.tar.gz"
    local action=install tool
    local tools=(tar gzip sha256sum)
    case ${1:-} in
        --uninstall) action=uninstall; shift ;;
        --rollback) action=rollback ;;
        --help|-h)
            echo 'Usage: bootstrap.sh [--uninstall | --rollback] [installer options]'
            echo 'Builds Lilt with stable Rust and installs under ~/.local by default.'
            return ;;
        *) tools+=(cargo rustc cc pkg-config readelf) ;;
    esac
    if [[ $(uname -s) != Linux ]] || (( EUID == 0 )); then
        echo 'Run this installer as your regular Linux desktop user.' >&2
        return 1
    fi
    for tool in "${tools[@]}"; do
        command -v "$tool" >/dev/null || { echo "Missing required command: $tool" >&2; return 1; }
    done
    if [[ $action == install ]] && ! pkg-config --exists xkbcommon; then
        echo 'Install the libxkbcommon development files (libxkbcommon-dev on Debian/Ubuntu).' >&2
        return 1
    fi

    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    (
        cd "$work"
        if command -v wget >/dev/null; then
            wget --https-only -nv -O source.tar.gz "$url"
        elif command -v curl >/dev/null; then
            curl -fsSL --proto '=https' -o source.tar.gz "$url"
        else
            echo 'Install wget or curl to download Lilt.' >&2
            exit 1
        fi
        printf '%s  source.tar.gz\n' "$digest" | sha256sum -c -
        tar -xzf source.tar.gz
        cd "lilt-$commit"
        case $action in
            uninstall) ./uninstall.sh "$@" ;;
            rollback) ./install.sh "$@" ;;
            install)
                cargo build --release --locked --bins --target-dir target
                ./install.sh --source target/release "$@" ;;
        esac
    )
}

main "$@"
