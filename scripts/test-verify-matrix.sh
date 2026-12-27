#!/usr/bin/env bash
# Synthetic negative tests only. Never write fixtures to a real evidence tree.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
source scripts/matrix-common.sh
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export LILT_MATRIX_DIR="$root"
check() {
    local expected=$1 rc=0
    shift
    ./scripts/verify-matrix.sh --evidence-only "$@" > "$root/result" || rc=$?
    if (( rc != expected )); then cat "$root/result" >&2; exit 1; fi
}
reject_wayland() {
    check 1 --allow-partial
    grep -Eq '^\[FAIL\] wayland matrix summary .*FAIL=[1-9]' "$root/result"
    grep -q '1 FAIL$' "$root/result"
}
check 1
grep -q '3 FAIL$' "$root/result"
for kind in distros x11 wayland; do : > "$root/$kind.tsv"; done
check 1
grep -q '3 FAIL$' "$root/result"
header=$'id\tlabel\timage\tstatus\tdetails'
printf '%s\n' "$header" > "$root/distros.tsv"
printf '%s\n' "$header" > "$root/x11.tsv"
wayland="$root/wayland.tsv"
printf '%s\n' "${header/image/role}" > "$wayland"
check 1
grep -q '3 FAIL$' "$root/result"

printf 'arch\tArch\tarchlinux\tPASS\tfixture\n' >> "$root/distros.tsv"
matrix_run "$root/distro-arch.log" distros arch printf '%s\n' 'Usage: lilt [--resident]' 'Usage: lilt [--resident]' LIFECYCLE=PASS DISTRO_RESULT=PASS_FULL
printf 'i3\ti3\tdebian\tPASS\tfixture\n' >> "$root/x11.tsv"
matrix_run "$root/x11-i3.log" x11 i3 printf '%s\n' WM_ACTIVE=i3 'distinct_colors=30 size=460x157' 'X11 integration passed (i3): fixture'

row=$'sway\tSway\tlayer\tPASS\tfixture'
log="$root/wayland-sway.log"
write_row() { printf '%s\n' "${header/image/role}" "$@" > "$wayland"; }
write_row "$row"
reject_wayland
: > "$log"
reject_wayland
echo 'COMP_RESULT=PASS' > "$log"
reject_wayland
markers=(AUTO_ROLE=layer XDG_FALLBACK=PASS RESIDENT_PRESENT=PASS WTYPE_LAUNCH=Terminal COMP_RESULT=PASS)
matrix_run "$log" wayland sway printf '%s\n' "${markers[@]/Terminal/UNSUPPORTED}"
reject_wayland
matrix_run "$log" wayland other printf '%s\n' "${markers[@]}"
reject_wayland
late_failure() { printf '%s\n' "${markers[@]}"; return 42; }
matrix_run "$log" wayland sway late_failure && exit 1
reject_wayland
matrix_run "$log" wayland sway printf '%s\n' COMP_RESULT=PASS
reject_wayland
matrix_run "$log" wayland sway printf '%s\n' "${markers[@]}"
check 0 --allow-partial
grep -q '3 WARN, 0 FAIL$' "$root/result"
check 1  # release verification refuses cropped coverage
for status in PARTIAL DERIVED BLOCKED SKIPPED FAIL UNKNOWN; do
    write_row "${row/PASS/$status}"
    reject_wayland
    check 1
    grep -q "sway=$status" "$root/result"
done
for invalid in "$row"$'\textra' "${row%$'\t'*}" "${row/Sway/}" "${row/layer/xdg}" "${row/sway/..}"; do
    write_row "$invalid"
    reject_wayland
done
write_row "$row" "$row"
reject_wayland
write_row "$row" $'river\tRiver\tlayer\tFAIL\tfixture'
reject_wayland
write_row "$row" $'river\tRiver\tlayer\tFAIL\tfixture' $'kwin\tKWin\tlayer\tUNKNOWN\tfixture'
check 1 --allow-partial
grep -q 'wayland matrix summary .*FAIL=2' "$root/result"
grep -q '2 FAIL$' "$root/result"
echo "Verifier rejection and partial-coverage tests passed"
