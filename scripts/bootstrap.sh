#!/usr/bin/env bash
# Keep existing public links informative without running a second installer.
set -euo pipefail
printf '%s\n' 'Lilt has moved to a single installer. Download install.sh directly.' \
    'https://raw.githubusercontent.com/kodejeet/lilt/main/install.sh' >&2
exit 1
