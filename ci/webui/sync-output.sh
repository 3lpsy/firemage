#!/usr/bin/env bash
# Usage: sync-output.sh STAGING DESTINATION; moves only changed files into DESTINATION, so the host
# build's embedded inputs keep their mtimes when the generated UI did not change.
set -euo pipefail
source="$(realpath -ms "${1:?usage: sync-output.sh STAGING DESTINATION}")"
destination="$(realpath -ms "${2:?usage: sync-output.sh STAGING DESTINATION}")"
[[ "$source/" != "$destination/"* && "$destination/" != "$source/"* ]] \
    || { echo 'UI staging and destination directories must be separate' >&2; exit 1; }
[[ -f "$source/index.html" && ! -L "$source/index.html" ]] || { echo 'Generated UI must contain index.html' >&2; exit 1; }
# Check both trees before changing anything.
for tree in "$source" "$destination"; do
    [[ ! -L "$tree" ]] || { echo "Expected a regular directory: $tree" >&2; exit 1; }
    [[ ! -e "$tree" || -z "$(find "$tree" ! -type f ! -type d -print -quit)" ]] \
        || { echo "UI bundles require regular files and directories: $tree" >&2; exit 1; }
done
mkdir -p "$destination"
# Entries whose kind changed or that the new bundle lacks go first, deepest first.
(cd "$destination" && find . -mindepth 1 -depth -print0) | while IFS= read -r -d '' name; do
    if [[ -d "$destination/$name" && ! -d "$source/$name" ]]; then rmdir -- "$destination/$name"
    elif [[ -f "$destination/$name" && ! -f "$source/$name" ]]; then rm -f -- "$destination/$name"; fi
done
(cd "$source" && find . -mindepth 1 -type d -print0) | while IFS= read -r -d '' name; do mkdir -p -- "$destination/$name"; done
# Staging sits beside the destination, so each replacement is an atomic rename.
(cd "$source" && find . -type f -print0) | while IFS= read -r -d '' name; do
    cmp -s -- "$source/$name" "$destination/$name" || mv -f -- "$source/$name" "$destination/$name"
done
