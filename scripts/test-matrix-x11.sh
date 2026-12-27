#!/usr/bin/env bash
# Exercise the native X11 backend across the 10-DE/WM matrix inside disposable
# Debian containers by reusing scripts/test-x11.sh with target/portable.
# Writes results to target/matrix-results/x11.tsv and per-WM logs.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

portable=${LILT_PORTABLE_DIR:-$PWD/target/portable}
out_dir=${LILT_MATRIX_DIR:-$PWD/target/matrix-results}
img_trixie=${LILT_X11_IMAGE:-lilt-x11-trixie-v2}
img_bookworm=${LILT_X11_BOOKWORM_IMAGE:-lilt-x11-bookworm}
source scripts/matrix-common.sh
mkdir -p "$out_dir"
tsv="$out_dir/x11.tsv"

declare -a filter=()
rebuild_image=0
while (( $# > 0 )); do
    case "$1" in
        --rebuild-image) rebuild_image=1 ;;
        -h|--help)
            echo "Usage: ./scripts/test-matrix-x11.sh [--rebuild-image] [wm ...]"
            echo "WMs: kwin_x11 gnome-xorg xfce xfce-nocmp cinnamon mate i3 openbox awesome bspwm dwm"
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
    printf '%-14s %-10s %s\n' "$id" "$status" "$detail"
}

[[ -x $portable/lilt && -x $portable/lilt-ui ]] || {
    echo "Missing portable binaries in $portable" >&2
    exit 2
}

# Each invocation records one run. Never mix old rows with a filtered rerun.
printf 'id\tlabel\timage\tstatus\tdetails\n' > "$tsv"

ensure_trixie() {
    if (( rebuild_image )) || ! docker image inspect "$img_trixie" >/dev/null 2>&1; then
        echo "Building reusable X11 trixie test image: $img_trixie"
        docker build -t "$img_trixie" - <<'DOCKERFILE'
FROM debian:trixie
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get -o Acquire::Retries=3 update && \
    apt-get install -y --no-install-recommends \
      xvfb dbus-x11 libglib2.0-bin libxkbcommon0 xkb-data libx11-6 libxtst6 \
      xclip x11-xkb-utils python3 fontconfig fonts-dejavu-core libgl1-mesa-dri \
      openbox i3-wm xfwm4 xfce4-session mate-desktop-common mate-settings-daemon-common marco muffin cinnamon kwin-x11 \
      awesome bspwm dwm && \
    rm -rf /var/lib/apt/lists/*
DOCKERFILE
    fi
}

ensure_bookworm() {
    if (( rebuild_image )) || ! docker image inspect "$img_bookworm" >/dev/null 2>&1; then
        echo "Building reusable X11 bookworm image (GNOME Xorg + MATE session): $img_bookworm"
        docker build -t "$img_bookworm" - <<'DOCKERFILE'
FROM debian:12
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get -o Acquire::Retries=3 update && \
    apt-get install -y --no-install-recommends \
      xvfb dbus-x11 libglib2.0-bin libxkbcommon0 xkb-data libx11-6 libxtst6 \
      xclip x11-xkb-utils python3 fontconfig fonts-dejavu-core libgl1-mesa-dri \
      gnome-session-bin gnome-shell mutter mate-session-manager mate-desktop-common mate-settings-daemon-common marco && \
    rm -rf /var/lib/apt/lists/*
DOCKERFILE
    fi
}

run_wm() {
    local id=$1 label=$2 image=$3 wm_cmd=$4
    local log="$out_dir/x11-$id.log"
    if [[ $image == "$img_trixie" ]]; then
        ensure_trixie
    else
        ensure_bookworm
    fi
    local extra_env=()
    if [[ $id == dwm ]]; then
        extra_env+=(-e "LILT_X11_SKIP_ALT_DIGITS=1")
    fi
    if matrix_run "$log" x11 "$id" timeout --kill-after=5 120 docker run --rm "${extra_env[@]}" \
        -v "$PWD/scripts/test-x11.sh:/test-x11.sh:ro" \
        -v "$portable:/bin-lilt:ro" \
        -e "LILT_TEST_BIN=/bin-lilt" \
        -e "LILT_SKIP_PROBE=1" \
        -e "LIBGL_ALWAYS_SOFTWARE=1" \
        -e "LILT_X11_WM=$wm_cmd" \
        "$image" bash -eu -c '
export HOME=/tmp/wm-home
# GNOME Shell queries the system bus at startup. Keep it inside the container.
if [[ $LILT_X11_WM == gnome-shell* ]]; then
    DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
    export DBUS_SYSTEM_BUS_ADDRESS
fi
mkdir -p "$HOME/.config/i3" "$HOME/.config/bspwm"
printf "%s\n" "font pango:DejaVu Sans 8" > "$HOME/.config/i3/config"
printf "%s\n" "#!/bin/sh" "bspc config border_width 1" > "$HOME/.config/bspwm/bspwmrc"
chmod +x "$HOME/.config/bspwm/bspwmrc"
mkdir -p /tmp/repo/scripts
cp /test-x11.sh /tmp/repo/scripts/test-x11.sh
chmod +x /tmp/repo/scripts/test-x11.sh
bash /tmp/repo/scripts/test-x11.sh
' </dev/null; then
        if [[ $id == dwm ]]; then
            record "$id" "$label" "$image" "PASS" "scripts/test-x11.sh passed under '$wm_cmd' (Alt+1/2 skipped: dwm default Mod1+digit tag binding)"
        else
            record "$id" "$label" "$image" "PASS" "scripts/test-x11.sh passed under '$wm_cmd'"
        fi
    else
        reason=$(tail -n 3 "$log" | tr '\n\t' '  ' | cut -c1-160 || echo "see log")
        record "$id" "$label" "$image" "FAIL" "$reason"
    fi
}

specs=(
    "kwin_x11|KDE Plasma (kwin_x11)|$img_trixie|kwin_x11 --no-kactivities"
    "gnome-xorg|GNOME Xorg (gnome-session)|$img_bookworm|gnome-shell --x11 --mode=user"
    "xfce|XFCE (xfwm4 --compositor=on)|$img_trixie|xfwm4 --compositor=on"
    "xfce-nocmp|XFCE (xfwm4 --compositor=off)|$img_trixie|xfwm4 --compositor=off"
    "cinnamon|Cinnamon (muffin)|$img_trixie|muffin --replace"
    "mate|MATE (marco)|$img_trixie|marco --replace"
    "i3|i3|$img_trixie|i3 -c /tmp/wm-home/.config/i3/config"
    "openbox|Openbox|$img_trixie|openbox"
    "awesome|AwesomeWM|$img_trixie|awesome"
    "bspwm|bspwm|$img_trixie|bspwm"
    "dwm|DWM|$img_trixie|dwm"
)

for spec in "${specs[@]}"; do
    IFS='|' read -r id label image wm_cmd <<< "$spec"
    want "$id" || continue
    run_wm "$id" "$label" "$image" "$wm_cmd"
done
