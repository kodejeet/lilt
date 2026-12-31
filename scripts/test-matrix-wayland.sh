#!/usr/bin/env bash
# Exercise Lilt across the 10-compositor Wayland matrix inside an isolated
# Arch Linux container (plus optional host GNOME/Mutter delegation).
# Writes results to target/matrix-results/wayland.tsv and per-compositor logs.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

portable=${LILT_PORTABLE_DIR:-$PWD/target/portable}
probe_dir=${LILT_PROBE_DIR:-$PWD/target/probe/release}
out_dir=${LILT_MATRIX_DIR:-$PWD/target/matrix-results}
img=${LILT_WAYLAND_IMAGE:-lilt-wayland-arch}
source scripts/matrix-common.sh
mkdir -p "$out_dir"
tsv="$out_dir/wayland.tsv"

declare -a filter=()
rebuild_image=0
daemon_dri=0
while (( $# > 0 )); do
    case "$1" in
        --rebuild-image) rebuild_image=1 ;;
        --dri) daemon_dri=1 ;;
        -h|--help)
            echo "Usage: ./scripts/test-matrix-wayland.sh [--rebuild-image] [--dri] [compositor ...]"
            echo "Compositors: mutter kwin hyprland sway niri wayfire river labwc weston cosmic"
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
    local id=$1 label=$2 role=$3 status=$4 detail=$5
    printf '%s\t%s\t%s\t%s\t%s\n' "$id" "$label" "$role" "$status" "$detail" >> "$tsv"
    printf '%-14s %-12s %-10s %s\n' "$id" "$role" "$status" "$detail"
}

[[ -x $portable/lilt && -x $portable/lilt-ui ]] || {
    echo "Missing portable binaries in $portable" >&2
    exit 2
}
if [[ ! -x $probe_dir/lilt-ui ]]; then
    cargo +stable build --locked --release \
        --features probe --target-dir target/probe --bins
fi

# Each invocation records one run. Never mix old rows with a filtered rerun.
printf 'id\tlabel\trole\tstatus\tdetails\n' > "$tsv"

if (( rebuild_image )) || ! docker image inspect "$img" >/dev/null 2>&1; then
    echo "Building reusable Wayland test image: $img"
    docker build -t "$img" - <<'DOCKERFILE'
FROM archlinux:latest
RUN pacman -Syu --noconfirm && \
    pacman -S --noconfirm --needed \
      bash coreutils procps-ng dbus glib2 libxkbcommon xkeyboard-config \
      fontconfig ttf-dejavu mesa vulkan-swrast xorg-xwayland wtype \
      hyprland niri river cosmic-comp sway wayfire labwc weston \
      kwin mutter && \
    pacman -Scc --noconfirm
RUN pacman -S --noconfirm --needed gsettings-desktop-schemas && pacman -Scc --noconfirm
RUN pacman -Rdd --noconfirm river && pacman -S --noconfirm --needed river-classic && pacman -Scc --noconfirm
RUN useradd -m -U tester
DOCKERFILE
fi

dri_args=()
if (( daemon_dri )) || [[ -e /dev/dri/renderD128 ]]; then
    # The Docker daemon and CLI may have different device namespaces.
    dri_gid=$(docker run --rm --network none --device /dev/dri/renderD128:/dev/dri/renderD128:rw \
        "$img" stat -c %g /dev/dri/renderD128)
    dri_args=(--device /dev/dri/renderD128:/dev/dri/renderD128:rw --group-add "$dri_gid")
fi

run_compositor() {
    local id=$1 label=$2 expect_role=$3
    local log="$out_dir/wayland-$id.log"
    local mode=${4:-sw}
    local extra_docker=(--cap-add=SYS_NICE)
    if [[ $mode == dri ]]; then
        (( ${#dri_args[@]} > 0 )) || return 1
        extra_docker+=("${dri_args[@]}")
    fi
    matrix_run "$log" wayland "$id" timeout 90 docker run --rm --network none -i "${extra_docker[@]}" \
        -v "$portable:/bin-lilt:ro" \
        -v "$probe_dir:/bin-probe:ro" \
        "$img" bash -s "$id" "$expect_role" <<'SESSION'
set -euo pipefail
comp=$1
expected=$2
export HOME=/home/tester
mkdir -p "$HOME"/{run,config,cache,data/applications,empty}
chown -R tester:tester "$HOME"
chmod 700 "$HOME/run"
for name in Editor Files Terminal; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/sh "%s/record" %s\n' \
        "$name" "$HOME" "$name" > "$HOME/data/applications/$name.desktop"
done
echo 'echo "$1" >> "$HOME/launched"' > "$HOME/record"
chown -R tester:tester "$HOME/data" "$HOME/record"

cat > "$HOME/sway.conf" <<'CONF'
xwayland disable
output * mode 1280x800
CONF
cat > "$HOME/hypr.lua" <<'CONF'
hl.config({ debug = { disable_logs = false, enable_stdout_logs = true } })
CONF
cat > "$HOME/niri.kdl" <<'CONF'
output "WL-1" {
    mode "1280x800@60"
}
CONF
cat > "$HOME/wayfire.ini" <<'CONF'
[core]
plugins =
[output:HEADLESS-1]
mode = 1280x800@60
CONF
cat > "$HOME/config/rc.xml" <<'CONF'
<labwc_config/>
CONF
cat > "$HOME/river.init" <<'CONF'
#!/bin/sh
exit 0
CONF
chmod +x "$HOME/river.init"
chown -R tester:tester "$HOME"

if [ -e /dev/dri/renderD128 ]; then
    dri_g=$(stat -c %g /dev/dri/renderD128)
    priv=(setpriv --reuid=tester --regid=tester --groups="$dri_g")
else
    priv=(setpriv --reuid=tester --regid=tester --clear-groups)
fi
"${priv[@]}" env HOME=/home/tester bash -c "
set -euo pipefail
export HOME=/home/tester XDG_RUNTIME_DIR=/home/tester/run XDG_CONFIG_HOME=/home/tester/config
export XDG_CACHE_HOME=/home/tester/cache XDG_DATA_HOME=/home/tester/data XDG_STATE_HOME=/home/tester/state
export XDG_DATA_DIRS=/home/tester/empty LILT_HISTORY=/home/tester/history
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET SWAYSOCK I3SOCK HYPRLAND_INSTANCE_SIGNATURE

comp='$comp'
dbus-run-session bash -eu -o pipefail -s \"\$comp\" <<'INNER'
comp=\$1
wm=
nested_parent=
ui=
cleanup() {
    [ -n \"\$ui\" ] && kill \"\$ui\" 2>/dev/null || true
    [ -n \"\$wm\" ] && kill \"\$wm\" 2>/dev/null || true
    [ -n \"\$nested_parent\" ] && kill \"\$nested_parent\" 2>/dev/null || true
    wait 2>/dev/null || true
}
trap cleanup EXIT

wait_for() {
    local i
    for i in \$(seq 1 150); do
        if \"\$@\"; then return 0; fi
        sleep 0.05
    done
    return 1
}

find_wayland() {
    local s
    for s in \"\$XDG_RUNTIME_DIR\"/wayland-*; do
        case \"\$s\" in *.lock) continue ;; esac
        if [ -S \"\$s\" ]; then
            case \"\${s##*/}\" in
                \"\${PARENT_WL:-}\") continue ;;
            esac
            export WAYLAND_DISPLAY=\${s##*/}
            return 0
        fi
    done
    return 1
}

start_sway_parent() {
    WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman \
        sway -c \"\$HOME/sway.conf\" >\"\$HOME/parent.log\" 2>&1 &
    nested_parent=\$!
    PARENT_WL=\"\" wait_for find_wayland || { echo 'parent sway failed'; cat \"\$HOME/parent.log\"; exit 1; }
    export PARENT_WL=\"\$WAYLAND_DISPLAY\"
    unset WAYLAND_DISPLAY
}

start_sway_gles2_parent() {
    WLR_RENDERER_ALLOW_SOFTWARE=1 WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128 \
        sway -c \"\$HOME/sway.conf\" >\"\$HOME/parent.log\" 2>&1 &
    nested_parent=\$!
    PARENT_WL=\"\" wait_for find_wayland || { echo 'parent gles2 sway failed'; cat \"\$HOME/parent.log\"; exit 1; }
    sleep 0.5
    export PARENT_WL=\"\$WAYLAND_DISPLAY\"
    unset WAYLAND_DISPLAY
}

start_mutter_parent() {
    XDG_DATA_DIRS=/usr/local/share:/usr/share XDG_CURRENT_DESKTOP=GNOME \
        mutter --wayland --headless --virtual-monitor 1280x800 >\"\$HOME/parent.log\" 2>&1 &
    nested_parent=\$!
    PARENT_WL=\"\" wait_for find_wayland || { echo 'parent mutter failed'; cat \"\$HOME/parent.log\"; exit 1; }
    sleep 1.0
    export PARENT_WL=\"\$WAYLAND_DISPLAY\"
    unset WAYLAND_DISPLAY
}

start_kwin_parent() {
    QT_QPA_PLATFORM=offscreen XDG_CURRENT_DESKTOP=KDE \
        kwin_wayland --virtual --width 1280 --height 800 --no-lockscreen --socket wayland-1 >\"\$HOME/parent.log\" 2>&1 &
    nested_parent=\$!
    PARENT_WL=\"\" wait_for find_wayland || { echo 'parent kwin failed'; cat \"\$HOME/parent.log\"; exit 1; }
    sleep 1.0
    export PARENT_WL=\"\$WAYLAND_DISPLAY\"
    unset WAYLAND_DISPLAY
}

export XDG_SESSION_TYPE=wayland
case \"\$comp\" in
    sway)
        export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman XDG_CURRENT_DESKTOP=sway
        sway -c \"\$HOME/sway.conf\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    wayfire)
        export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman XDG_CURRENT_DESKTOP=wayfire
        wayfire -c \"\$HOME/wayfire.ini\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    labwc)
        export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman XDG_CURRENT_DESKTOP=labwc
        labwc -C \"\$HOME/config\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    river)
        export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman XDG_CURRENT_DESKTOP=river
        river -c \"\$HOME/river.init\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    weston)
        export XDG_CURRENT_DESKTOP=weston
        weston --backend=headless --width=1280 --height=800 --socket=wayland-1 >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    hyprland)
        # A software Mutter parent may only advertise linux-dmabuf v3.
        if [ -e /dev/dri/renderD128 ]; then start_sway_gles2_parent; else start_mutter_parent; fi
        export WAYLAND_DISPLAY=\"\$PARENT_WL\" XDG_CURRENT_DESKTOP=Hyprland
        Hyprland -c \"\$HOME/hypr.lua\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    kwin)
        export QT_QPA_PLATFORM=offscreen XDG_CURRENT_DESKTOP=KDE
        kwin_wayland --virtual --no-lockscreen --width 1280 --height 800 --socket wayland-2 >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        sleep 0.6
        ;;
    mutter)
        export XDG_DATA_DIRS=/usr/local/share:/usr/share XDG_CURRENT_DESKTOP=GNOME
        mutter --wayland --headless --virtual-monitor 1280x800 >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    niri)
        start_sway_parent
        export WAYLAND_DISPLAY=\"\$PARENT_WL\" XDG_CURRENT_DESKTOP=niri
        niri -c \"\$HOME/niri.kdl\" >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    cosmic)
        start_sway_gles2_parent
        export LANG=C.UTF-8 WAYLAND_DISPLAY=\"\$PARENT_WL\" XDG_CURRENT_DESKTOP=COSMIC
        cosmic-comp --no-xwayland >\"\$HOME/wm.log\" 2>&1 &
        wm=\$!
        ;;
    *)
        echo \"Unknown compositor: \$comp\" >&2; exit 2 ;;
esac

if ! wait_for find_wayland; then
    echo \"COMPOSITOR_START_FAILED=\$comp\"
    tail -n 40 \"\$HOME/wm.log\" || true
    exit 1
fi
echo \"WAYLAND_DISPLAY=\$WAYLAND_DISPLAY\"

# 1. Probe automatic role selection and forced xdg-shell fallback.
LILT_TIMING=1 LILT_WAYLAND_SHELL=auto timeout 8 /bin-probe/lilt-ui >\"\$HOME/auto.out\" 2>\"\$HOME/auto.err\" || {
    echo 'AUTO_PROBE_FAILED'
    tail -n 20 \"\$HOME/wm.log\" || true
    cat \"\$HOME/auto.err\"
    tail -n 30 \"\$HOME/wm.log\" || true
    exit 1
}
grep -q '^frame ' \"\$HOME/auto.out\"
auto_role=xdg
if grep -q '^timing layer configure ' \"\$HOME/auto.err\"; then
    auto_role=layer
elif ! grep -q '^timing configure ' \"\$HOME/auto.err\"; then
    echo 'AUTO_NO_CONFIGURE'
    cat \"\$HOME/auto.err\"
    exit 1
fi
echo \"AUTO_ROLE=\$auto_role\"
[[ \"\$auto_role\" == \"$expected\" ]] || exit 1

LILT_TIMING=1 LILT_WAYLAND_SHELL=xdg timeout 8 /bin-probe/lilt-ui >\"\$HOME/xdg.out\" 2>\"\$HOME/xdg.err\" || {
    echo 'XDG_PROBE_FAILED'
    tail -n 15 \"\$HOME/wm.log\" || true
    cat \"\$HOME/xdg.err\"
    exit 1
}
grep -q '^frame ' \"\$HOME/xdg.out\"
grep -q '^timing configure ' \"\$HOME/xdg.err\"
echo 'XDG_FALLBACK=PASS'

# 2. Live portable resident activation + visibility check.
/bin-lilt/lilt-ui --resident >\"\$HOME/res.out\" 2>\"\$HOME/res.err\" &
ui=\$!
ready() {
    gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
        -m org.freedesktop.DBus.NameHasOwner local.lilt.Launcher 2>/dev/null | grep -q true
}
visible() { grep -q 'memfd:smithay' \"/proc/\$ui/maps\" 2>/dev/null; }
hidden() { kill -0 \"\$ui\" 2>/dev/null && ! visible; }
wait_for ready
timeout 5 /bin-lilt/lilt
if wait_for visible; then
    echo 'RESIDENT_PRESENT=PASS'
else
    echo 'RESIDENT_PRESENT=FAIL'
    cat \"\$HOME/res.err\" || true
    exit 1
fi

# 3. Optional wtype typing + Return launch if compositor exposes virtual keyboard.
if timeout 5 wtype -s 100 term -s 100 -k Return >/dev/null 2>&1; then
    if wait_for test -s \"\$HOME/launched\"; then
        echo \"WTYPE_LAUNCH=\$(cat \"\$HOME/launched\")\"
    else
        echo 'WTYPE_LAUNCH=NO_LAUNCH'
        exit 1
    fi
else
    echo 'WTYPE_LAUNCH=UNSUPPORTED'
fi
echo \"COMP_RESULT=PASS\"
INNER
"
SESSION
}

specs=(
    "mutter|GNOME/Mutter|xdg"
    "kwin|KDE Plasma/KWin|layer"
    "hyprland|Hyprland|layer"
    "sway|Sway|layer"
    "niri|Niri|layer"
    "wayfire|Wayfire|layer"
    "river|River|layer"
    "labwc|Labwc|layer"
    "weston|Weston|xdg"
    "cosmic|COSMIC (cosmic-comp)|layer"
)

for spec in "${specs[@]}"; do
    IFS='|' read -r id label expect_role <<< "$spec"
    want "$id" || continue
    mode=sw
    if [[ $id == hyprland || $id == cosmic || $id == kwin ]]; then
        [[ ${#dri_args[@]} -gt 0 ]] && mode=dri
    fi
    if run_compositor "$id" "$label" "$expect_role" "$mode"; then
        role=$(awk -F= '/^AUTO_ROLE=/ {print $2; exit}' "$out_dir/wayland-$id.log" || echo unknown)
        wtype=$(awk -F= '/^WTYPE_LAUNCH=/ {print $2; exit}' "$out_dir/wayland-$id.log" || echo unknown)
        record "$id" "$label" "$role" "PASS" "auto=$role (expected $expect_role), xdg_fallback=PASS, resident=PASS, wtype=$wtype ($mode)"
    elif [[ $mode == sw && ${#dri_args[@]} -gt 0 ]] && run_compositor "$id" "$label" "$expect_role" dri; then
        role=$(awk -F= '/^AUTO_ROLE=/ {print $2; exit}' "$out_dir/wayland-$id.log" || echo unknown)
        wtype=$(awk -F= '/^WTYPE_LAUNCH=/ {print $2; exit}' "$out_dir/wayland-$id.log" || echo unknown)
        record "$id" "$label" "$role" "PASS" "auto=$role (expected $expect_role), xdg_fallback=PASS, resident=PASS, wtype=$wtype (dri)"
    else
        reason=$(tail -n 3 "$out_dir/wayland-$id.log" | tr '\n\t' '  ' | cut -c1-160 || echo "see log")
        record "$id" "$label" "$expect_role" "BLOCKED" "$reason"
    fi
done
