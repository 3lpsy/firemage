#!/usr/bin/env bash
# Reject guest executables that depend on a loader or shared libraries: Linux x86_64 ELF64, no
# PT_INTERP and no DT_NEEDED entry, so the binary runs in any guest root.
set -euo pipefail
file="${1:?usage: validate-guest.sh GUEST_EXECUTABLE}"
fail() { echo "Invalid guest binary: $*" >&2; exit 1; }
[[ -f "$file" && -r "$file" ]] || fail "cannot read $file"
size="$(stat -c %s -- "$file")"
# One little-endian unsigned field; values past 2^60 are treated as invalid, never wrapped.
field() {
    local value
    value="$(od -An -t "u$2" -j "$1" -N "$2" -- "$file" | tr -d ' \n')"
    [[ "$value" =~ ^[0-9]{1,18}$ ]] || fail 'truncated or oversized ELF field'
    printf '%s' "$value"
}
(( size >= 64 )) && [[ "$(od -An -tx1 -N7 -- "$file" | tr -d ' \n')" == 7f454c46020101 ]] \
    || fail 'expected ELF64 little-endian executable'
kind="$(field 16 2)"
machine="$(field 18 2)"
[[ "$kind" == 2 || "$kind" == 3 ]] && [[ "$machine" == 62 ]] || fail 'expected Linux x86_64 executable'
offset="$(field 32 8)"
entry="$(field 54 2)"
count="$(field 56 2)"
(( entry == 56 && count > 0 && count <= 1024 && offset + entry * count <= size )) || fail 'invalid ELF program table'
load=false
for (( index = 0; index < count; index++ )); do
    header=$(( offset + entry * index ))
    type="$(field "$header" 4)"
    case "$type" in
        1) load=true ;;
        3) fail 'guest must not have a dynamic interpreter' ;;
        2)
            start="$(field $(( header + 8 )) 8)"
            length="$(field $(( header + 32 )) 8)"
            (( start + length <= size && length % 16 == 0 )) || fail 'invalid ELF dynamic section'
            # Each entry is a tag and a value; DT_NEEDED (1) names a shared library.
            tag=true
            for value in $(od -An -t u8 -v -j "$start" -N "$length" -- "$file"); do
                if [[ "$tag" == true && "$value" == 1 ]]; then fail 'guest must not depend on shared libraries'; fi
                if [[ "$tag" == true ]]; then tag=false; else tag=true; fi
            done ;;
    esac
done
[[ "$load" == true ]] || fail 'guest has no loadable segments'
