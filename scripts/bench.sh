#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
export LC_NUMERIC=C

positive() {
    [[ $1 =~ ^[1-9][0-9]*$ ]] || { echo "Expected a positive integer" >&2; exit 2; }
}

ticks() {
    # Remove PID and parenthesized comm. Fields 14 and 15 become 12 and 13.
    awk '{sub(/^.*\) /, ""); print $12 + $13}' "/proc/$1/stat"
}

case ${1:-} in
    search)
        cargo +stable build --locked --release --target-dir target --no-default-features --example search
        exec target/release/examples/search
        ;;
    activation)
        # Reuse the release intermediates while keeping instrumented binaries separate.
        CARGO_BUILD_BUILD_DIR="$PWD/target" cargo +stable build --locked --release \
            --features probe --target-dir target/probe \
            --bins --example activation
        # Timeout covers the entire process group, including the hidden probe.
        exec timeout --kill-after=5s "${TIMEOUT:-180s}" target/probe/release/examples/activation
        ;;
    idle)
        pid=${2:?provide a live Lilt PID}
        positive "$pid"
        duration=${IDLE_SECONDS:-15}
        positive "$duration"
        [[ $(<"/proc/$pid/comm") == lilt* ]] || { echo "Expected a lilt process" >&2; exit 2; }
        hz=$(getconf CLK_TCK)
        start=$(cut -d' ' -f1 /proc/uptime)
        before=$(ticks "$pid")
        sleep "$duration"
        after=$(ticks "$pid")
        stop=$(cut -d' ' -f1 /proc/uptime)
        awk -v t="$((after-before))" -v hz="$hz" -v start="$start" -v stop="$stop" \
            'BEGIN {printf "idle_seconds=%.2f cpu_ticks=%d cpu_percent_one_core=%.4f\n", stop-start,t,100*t/hz/(stop-start)}'
        awk '/^(Rss|Pss):/ { print $1, $2, "KiB" }' "/proc/$pid/smaps_rollup"
        ;;
    size)
        source scripts/paths.sh
        stat -c 'release_bytes=%s' target/release/lilt
        stat -c 'release_ui_bytes=%s' target/release/lilt-ui
        if [[ ! -f $binary || ! -f $ui_binary || ! -f $desktop ]]; then
            echo "No per-user installation found. Installed footprint unavailable."
            exit 0
        fi
        check_ownership
        files=("$binary" "$ui_binary" "$desktop")
        for key in "${all_icons[@]}"; do
            if [[ -f ${paths[$key]} ]]; then files+=("${paths[$key]}"); fi
        done
        if [[ -f $settings ]]; then files+=("$settings"); fi
        if [[ -f $unit ]]; then files+=("$unit"); fi
        echo "Installed bytes (logical then allocated)"
        du -bc -- "${files[@]}"
        du -B1 -c -- "${files[@]}"
        ;;
    build)
        mode=${2:-release}
        case "$mode" in
            release) cmd=(scripts/release.sh) ;;
            stable|cranelift) cmd=(scripts/dev.sh "$mode") ;;
            *) echo "Expected release, stable or cranelift" >&2; exit 2 ;;
        esac
        [[ -f Cargo.lock ]] || { echo "Resolve and fetch locked dependencies first" >&2; exit 1; }
        if [[ ${SCOPE:-0} == 1 ]]; then
            # Run in a fresh foreground cgroup to include concurrent compilers.
            exec systemd-run --user --quiet --scope --property=MemoryAccounting=yes \
                env SCOPE=inside "$PWD/scripts/bench.sh" build "$mode"
        fi
        mkdir -p target
        scratch=$(mktemp -d "$PWD/target/build-sample.XXXXXXXX")
        trap 'rm -rf -- "$scratch"' EXIT
        export CARGO_TARGET_DIR="$scratch" CARGO_NET_OFFLINE=true
        /usr/bin/time -f 'elapsed_s=%e largest_process_peak_rss_kib=%M' "${cmd[@]}"
        if [[ ${SCOPE:-0} == inside ]]; then
            group=$(awk -F: '$1 == "0" {print $3}' /proc/self/cgroup)
            peak=/sys/fs/cgroup$group/memory.peak
            if [[ -n $group && -r $peak ]]; then
                printf 'scope_peak_bytes=%s\n' "$(<"$peak")"
            else
                echo "cgroup v2 memory.peak unavailable" >&2
            fi
        fi
        du -sh -- "$scratch"
        ;;
    *)
        echo "Usage: $0 {search|activation|idle PID|size|build [release|stable|cranelift]}" >&2
        exit 2
        ;;
esac
