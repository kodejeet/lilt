# Capture the *outer* command status, including Docker startup and timeout
# failures. A marker printed by a process which later fails is not a pass.
matrix_run() {
    local log=$1 kind=$2 id=$3 rc=0
    shift 3
    printf 'LILT_MATRIX=%s/%s\n' "$kind" "$id" > "$log" || return 1
    "$@" >> "$log" 2>&1 || rc=$?
    printf '\nLILT_EXIT=%d\n' "$rc" >> "$log" || return 1
    return "$rc"
}
