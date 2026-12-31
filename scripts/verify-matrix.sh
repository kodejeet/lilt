#!/usr/bin/env bash
# Multi-verification checker for Lilt Phases 1-6. Cross-checks repository
# invariants, binary ABIs, dependency discipline, unsafe-code bounds, and
# matrix TSV entries against their backing log files without fabricating passes.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

out_dir=${LILT_MATRIX_DIR:-$PWD/target/matrix-results}
partial=0
evidence_only=0
for arg in "$@"; do
    case $arg in
        --allow-partial) partial=1 ;;
        --evidence-only) evidence_only=1 ;;
        *) echo "Usage: $0 [--allow-partial] [--evidence-only]" >&2; exit 2 ;;
    esac
done
report="$out_dir/verification-report.md"
mkdir -p "$out_dir"

fail=0
pass_count=0
warn_count=0

ok() {
    pass_count=$((pass_count + 1))
    printf '[PASS] %s (%s)\n' "$1" "$2"
    printf '| PASS | %s | %s |\n' "$1" "$2" >> "$report"
}
warn() {
    warn_count=$((warn_count + 1))
    printf '[WARN] %s (%s)\n' "$1" "$2"
    printf '| WARN | %s | %s |\n' "$1" "$2" >> "$report"
}
bad() {
    fail=$((fail + ${3:-1}))
    printf '[FAIL] %s (%s)\n' "$1" "$2"
    printf '| FAIL | %s | %s |\n' "$1" "$2" >> "$report"
}

{
    printf '# Lilt Multi-Verification Report\n\n'
    printf 'Generated: `%s` · Branch: `%s` · Commit: `%s`\n\n' \
        "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        "$(git rev-parse --abbrev-ref HEAD)" \
        "$(git rev-parse --short HEAD)"
    printf '| Result | Check | Evidence |\n'
    printf '| --- | --- | --- |\n'
} > "$report"

check_repository() {
    # Verify the recorded phase commits even in a detached full-history checkout.
    local ref branch sha
    for ref in main:f4773bd feat/portable-linux:2465208 feat/wayland-layer-shell:694e25d \
        feat/native-x11:1d9e581 feat/linux-packaging:6f31248 feat/extended-compat:52fb6e2; do
        branch=${ref%:*}
        sha=${ref#*:}
        if git merge-base --is-ancestor "$sha" HEAD; then
            ok "phase base $branch" "$sha is ancestor of HEAD"
        else
            bad "phase base $branch" "missing $sha (requires full history)"
        fi
    done

    local unsafe_hits
    unsafe_hits=$(grep -rEn '\bunsafe[[:space:]]*(\{|fn\b|impl\b|trait\b|extern\b)|allow\(unsafe_code\)' --include='*.rs' src | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
    if [[ $(printf '%s\n' "$unsafe_hits" | sed -E 's/:[0-9]+:/:/') == $'src/ui/draw.rs:#[allow(unsafe_code)]\nsrc/ui/draw.rs:    unsafe { MmapOptions::new().len(length).map(file) }' ]]; then
        ok "unsafe-code boundary" "one audited mapping in src/ui/draw.rs"
    else
        bad "unsafe-code boundary" "unexpected unsafe usage or missing mapping"
    fi

    # 3. Heavyweight framework absence in Cargo.lock.
    if grep -qE '^name = "(gtk|qt|webkit|electron|tao|winit|cairo|pango|gio|glib)"' Cargo.lock; then
        bad "no heavy frameworks" "forbidden crate found in Cargo.lock"
    else
        ok "no heavy frameworks" "Cargo.lock free of gtk/qt/webkit/electron/tao/winit/cairo/pango/gio/glib"
    fi

    # 4. Check both binaries, including the architecture and libc in the label.
    source scripts/paths.sh
    check_bin_pair "portable x86_64" target/portable x86_64 glibc 2.34
    check_bin_pair "musl x86_64" target/musl x86_64 musl unknown
    check_bin_pair "ARM64" target/arm64 aarch64 glibc 2.39

    local script
    for script in install.sh uninstall.sh scripts/*.sh packaging/metadata.sh; do
        if ! bash -n "$script"; then
            bad "shell syntax" "$script"
            return
        fi
    done
    ok "shell syntax" "all installer, QA and packaging scripts"
}

check_bin_pair() {
    local label=$1 dir=$2 arch=$3 libc=$4 baseline=$5 file needed
    if [[ ! -x $dir/lilt || ! -x $dir/lilt-ui ]]; then
        if (( partial )); then warn "$label binaries" "missing in $dir"
        else bad "$label binaries" "missing in $dir"; fi
        return
    fi
    for file in "$dir/lilt" "$dir/lilt-ui"; do
        if ! binary_compatible "$file" "$arch" "$libc" "$baseline"; then
            bad "$label ABI" "$file failed architecture/libc/relocation checks"
            return
        fi
        needed=$(LC_ALL=C readelf -d "$file" | awk -F'[][]' '/NEEDED/ {print $2}')
        if [[ $needed =~ libX11|libxcb|libxkbcommon-x11|libgtk|libQt|libsqlite3 ]]; then
            bad "$label NEEDED libs" "$file has unexpected dependencies"
            return
        fi
    done
    ok "$label ABI" "$arch $libc, both binaries"
}

if (( ! evidence_only )); then check_repository; fi
# A broken matrix can contain several independent errors. Include all in the total.
for kind in distros wayland x11; do
    rc=0
    summary=$(python3 scripts/verify-evidence.py "$out_dir" "$kind" "$partial") || rc=$?
    case $rc in
        0) ok "$kind matrix summary" "$summary" ;;
        3) warn "$kind matrix summary" "$summary" ;;
        *)
            count=1
            if [[ $summary =~ ^PASS=[0-9]+[[:space:]](INCOMPLETE=[0-9]+[[:space:]])?FAIL=([1-9][0-9]*) ]]; then
                count=${BASH_REMATCH[2]}
            fi
            bad "$kind matrix summary" "$summary" "$count" ;;
    esac
done
printf '\nSummary: %d PASS, %d WARN, %d FAIL\n' "$pass_count" "$warn_count" "$fail" | tee -a "$report"
(( fail == 0 ))
