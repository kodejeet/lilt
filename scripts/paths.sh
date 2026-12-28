# shellcheck shell=bash
# Share the same path, ownership and ABI checks with packaging and QA scripts.
# shellcheck source=install.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/../install.sh"
resolve_paths
