#!/usr/bin/env bash
# Package the pinned static clients, with a manifest of their digests, into the bundle the
# acceptance runner embeds. Deterministic: fixed order, owner, mode and time, gzip without a name.
set -euo pipefail
clients="${1:?usage: package.sh CLIENTS_DIR TARGET_DIR OUTPUT}"
target="${2:?usage: package.sh CLIENTS_DIR TARGET_DIR OUTPUT}"
output="${3:?usage: package.sh CLIENTS_DIR TARGET_DIR OUTPUT}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
digest() { sha256sum -- "$1" | cut -d ' ' -f 1; }
declare -A files=(
    [ios]="$clients/ios"
    [firemage-test-bluez]="$target/firemage-test-bluez"
    [firemage-test-ble]="$target/firemage-test-ble"
    [firemage-test-usbip]="$target/firemage-test-usbip"
    [firemage-guest]="${FIREMAGE_GUEST_BIN_PATH:?missing FIREMAGE_GUEST_BIN_PATH}"
)
for name in "${!files[@]}"; do
    bash "$root/ci/build/validate-guest.sh" "${files[$name]}" >/dev/null
done
patch_sha="$(digest "$root/ci/fixtures/hardware/go-ios-nullable-xctest.patch")"
[[ "$patch_sha" == 748350c289b9eecfa139a2ebfe51083eae529a04030b2a74b425483d66d765f4 ]] \
    || { echo 'go-ios patch differs from its pin' >&2; exit 1; }
compiler="$(< "$clients/go-version.txt")"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
names=()
entries='{}'
while IFS= read -r name; do
    install -m 0755 -- "${files[$name]}" "$stage/$name"
    entries="$(jq -c --arg name "$name" --arg sha256 "$(digest "$stage/$name")" \
        --argjson bytes "$(stat -c %s -- "$stage/$name")" '. + {($name): {sha256: $sha256, bytes: $bytes}}' <<< "$entries")"
    names+=("$name")
done < <(printf '%s\n' "${!files[@]}" | LC_ALL=C sort)
manifest="$(jq -S -n --arg compiler "${compiler%$'\n'}" --arg patch "$patch_sha" \
    --arg lock "$(digest "$root/Cargo.lock")" --argjson files "$entries" '{version: 1,
    go_ios: {version: "1.3.2", source_sha256: "669fd80ac8908792c0c5715680391f0f77149af7afa7ebc8361fd2d54ce50478",
        patch_sha256: $patch, compiler: $compiler},
    ble: {btleplug: "0.11.8", bluez_async: "0.8.2", lock_sha256: $lock}, files: $files}')"
printf '%s' "$manifest" > "$stage/manifest.json"
chmod 0644 "$stage/manifest.json"
mkdir -p "$(dirname "$output")"
tar -C "$stage" --format=ustar --owner=0 --group=0 --numeric-owner --mtime=@0 --no-recursion \
    -cf - -- "${names[@]}" manifest.json | gzip -n -9 > "$output.partial"
mv -- "$output.partial" "$output"
echo "Hardware fixture bundle SHA-256: $(digest "$output")"
