#!/bin/sh
# Verify linked ELF binaries for glibc <= 2.34 or musl portability, including
# weak version requirements and absence of DT_RELR packed relocations.
set -eu
export LC_ALL=C
dir=${1:-target/portable}
for name in lilt lilt-ui; do
    file="$dir/$name"
    tags=$(readelf --dynamic --wide "$file")
    interp=$(readelf --program-headers --wide "$file" | awk '/Requesting program interpreter:/ { sub(/.*: /,""); sub(/\].*/,""); print }')
    versions=$(readelf --version-info --wide "$file")
    if printf '%s\n' "$tags" | grep -q '(RELR)'; then
        echo "$file: packed relocations (DT_RELR) are not portable" >&2
        exit 1
    fi
    case "$interp" in
        *musl*)
            if printf '%s\n' "$versions" | grep -q 'GLIBC_'; then
                echo "$file: musl binary unexpectedly references glibc symbols" >&2
                exit 1
            fi
            echo "$file: musl ($interp), no DT_RELR, no glibc symbols"
            ;;
        *)
            if printf '%s\n' "$versions" | grep -Eq 'GLIBC_(ABI_|PRIVATE)'; then
                echo "$file: unsupported glibc ABI or private symbol" >&2
                exit 1
            fi
            printf '%s\n' "$versions" | awk -v file="$file" '
                /Name: GLIBC_[0-9]/ {
                    for (i = 1; i <= NF; ++i) {
                        if ($i !~ /^GLIBC_[0-9]/) continue
                        split(substr($i, 7), v, ".")
                        found = 1
                        if (v[1] > 2 || (v[1] == 2 && (v[2] > 34 || (v[2] == 34 && v[3] + 0 > 0)))) {
                            print file ": requires " $i ", rebuild against glibc 2.34 or older" > "/dev/stderr"
                            exit 1
                        }
                    }
                }
                END { if (!found) { print file ": no glibc versions" > "/dev/stderr"; exit 1 } }
            '
            echo "$file: glibc <= 2.34, no DT_RELR"
            ;;
    esac
done
