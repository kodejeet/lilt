#!/usr/bin/env bash
# Multi-verification checker for Lilt Phases 1-6. Cross-checks repository
# invariants, binary ABIs, dependency discipline, unsafe-code bounds, and
# matrix TSV entries against their backing log files without fabricating passes.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

out_dir=${LILT_MATRIX_DIR:-$PWD/target/matrix-results}
report="$out_dir/verification-report.md"
mkdir -p "$out_dir"

fail=0
pass_count=0
warn_count=0

ok() {
    pass_count=$((pass_count + 1))
    printf '[PASS] %s\n' "$1"
    printf '| PASS | %s | %s |\n' "$1" "$2" >> "$report"
}
warn() {
    warn_count=$((warn_count + 1))
    printf '[WARN] %s (%s)\n' "$1" "$2"
    printf '| WARN | %s | %s |\n' "$1" "$2" >> "$report"
}
bad() {
    fail=$((fail + 1))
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

# 1. Stacked branch ancestry & untouched main.
main_sha=$(git rev-parse --short main)
if [[ $main_sha == f4773bd ]]; then
    ok "main untouched" "main=$main_sha"
else
    bad "main untouched" "expected f4773bd, got $main_sha"
fi
for b in feat/portable-linux feat/wayland-layer-shell feat/native-x11 feat/linux-packaging feat/extended-compat; do
    if git merge-base --is-ancestor "$b" HEAD; then
        ok "ancestor $b" "$(git rev-parse --short "$b") is ancestor of HEAD"
    else
        bad "ancestor $b" "not ancestor of HEAD"
    fi
done

# 2. Unsafe-code audit: exactly one unsafe block in src/ui/draw.rs.
unsafe_hits=$(rg -n '\bunsafe\b' src/ | grep -v '^\([^:]*:[0-9]*:\s*//\)' | wc -l || true)
unsafe_files=$(rg -l '^\s*unsafe\b|\bunsafe\s*\{' src/ | sort | tr '\n' ' ')
if [[ $unsafe_files == "src/ui/draw.rs " ]]; then
    ok "unsafe-code boundary" "only src/ui/draw.rs contains unsafe block"
else
    bad "unsafe-code boundary" "found unsafe in: ${unsafe_files:-none}"
fi

# 3. Heavyweight framework absence in Cargo.lock.
if grep -qE '^name = "(gtk|qt|webkit|electron|tao|winit|cairo|pango|gio|glib)"' Cargo.lock; then
    bad "no heavy frameworks" "forbidden crate found in Cargo.lock"
else
    ok "no heavy frameworks" "Cargo.lock free of gtk/qt/webkit/electron/tao/winit/cairo/pango/gio/glib"
fi

# 4. Binary ABI & NEEDED checks.
check_bin_pair() {
    local label=$1 dir=$2 expect_kind=$3
    if [[ ! -x $dir/lilt || ! -x $dir/lilt-ui ]]; then
        warn "$label binaries" "missing in $dir"
        return 0
    fi
    if ./scripts/check-portable.sh "$dir" >/dev/null 2>&1; then
        local needed sz_lilt sz_ui
        needed=$(readelf -d "$dir/lilt-ui" | awk -F'[][]' '/NEEDED/ {print $2}' | tr '\n' ',' | sed 's/,$//')
        sz_lilt=$(stat -c %s "$dir/lilt")
        sz_ui=$(stat -c %s "$dir/lilt-ui")
        if echo "$needed" | grep -qE 'libX11|libxcb|libxkbcommon-x11|libgtk|libQt|libsqlite3'; then
            bad "$label NEEDED libs" "$needed"
        else
            ok "$label ABI ($expect_kind)" "lilt=${sz_lilt}B, lilt-ui=${sz_ui}B, NEEDED=$needed"
        fi
    else
        bad "$label ABI ($expect_kind)" "scripts/check-portable.sh failed on $dir"
    fi
}
check_bin_pair "portable x86_64" target/portable "glibc<=2.34"
check_bin_pair "musl x86_64" target/musl "musl"
if [[ -x target/arm64/lilt && -x target/arm64/lilt-ui ]]; then
    arch_info=$(readelf -h target/arm64/lilt-ui | awk '/Machine:/ {print $2}')
    needed=$(readelf -d target/arm64/lilt-ui | awk -F'[][]' '/NEEDED/ {print $2}' | tr '\n' ',' | sed 's/,$//')
    if [[ $arch_info == AArch64 ]] && ! echo "$needed" | grep -qE 'libX11|libxcb|libgtk|libQt|libsqlite3'; then
        ok "ARM64 binary" "Machine=$arch_info, NEEDED=$needed"
    else
        bad "ARM64 binary" "Machine=$arch_info, NEEDED=$needed"
    fi
else
    warn "ARM64 binary" "missing in target/arm64"
fi

# 5. Shell syntax check.
if bash -n install.sh uninstall.sh scripts/*.sh packaging/metadata.sh; then
    ok "shell syntax" "bash -n clean across installer/scripts/metadata"
else
    bad "shell syntax" "bash -n reported errors"
fi

# 6. Cross-check matrix TSV rows against backing logs.
verify_tsv() {
    local kind=$1 tsv="$out_dir/$1.tsv" prefix=$2 marker=$3
    if [[ ! -f $tsv ]]; then
        warn "$kind matrix" "$tsv not generated yet"
        return 0
    fi
    local p=0 partial=0 derived=0 blocked=0 failed=0 skipped=0
    while IFS=$'\t' read -r id label col3 status detail; do
        [[ $id == id ]] && continue
        case "$status" in
            PASS)
                local log="$out_dir/${prefix}-${id}.log"
                if [[ -s $log ]] && grep -q "$marker" "$log"; then
                    p=$((p + 1))
                else
                    bad "$kind:$id log proof" "PASS without '$marker' in $log"
                fi
                ;;
            PARTIAL) partial=$((partial + 1)) ;;
            DERIVED) derived=$((derived + 1)) ;;
            BLOCKED) blocked=$((blocked + 1)) ;;
            SKIPPED) skipped=$((skipped + 1)) ;;
            FAIL) failed=$((failed + 1)); bad "$kind:$id" "$detail" ;;
        esac
    done < "$tsv"
    if (( failed == 0 )); then
        ok "$kind matrix summary" "PASS=$p PARTIAL=$partial DERIVED=$derived BLOCKED=$blocked SKIPPED=$skipped FAIL=0"
    else
        warn "$kind matrix summary" "PASS=$p PARTIAL=$partial DERIVED=$derived BLOCKED=$blocked SKIPPED=$skipped FAIL=$failed"
    fi
}
verify_tsv distros distro "DISTRO_RESULT=PASS_FULL"
verify_tsv wayland wayland "COMP_RESULT=PASS"
verify_tsv x11 x11 "X11 integration passed"

printf '\nSummary: %d PASS, %d WARN, %d FAIL\n' "$pass_count" "$warn_count" "$fail" | tee -a "$report"
(( fail == 0 ))
