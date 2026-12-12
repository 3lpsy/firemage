#!/usr/bin/env bash
# Build and record the exact optional hardware kernel used by infrastructure tests.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
recipe="$root/ci/kernel/build.sh"
profile="$root/ci/kernel/hardware.config"
pins="$root/ci/kernel/source.json"
output="${1:?usage: build.sh OUTPUT_DIRECTORY}"
fail() { echo "hardware-kernel: $*" >&2; exit 1; }
digest() { sha256sum -- "$1" | cut -d ' ' -f 1; }
run() { printf '+ %s\n' "$*"; "$@"; }
pin() { jq -er --arg key "$1" '.[$key] | strings' "$pins"; }

version="$(pin version)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'source.json names no kernel version'
recipe_sha="$(digest "$recipe")" profile_sha="$(digest "$profile")"
jobs="${FIREMAGE_KERNEL_BUILD_JOBS:-2}"
if [[ ! "$jobs" =~ ^[1-9][0-9]?$ ]] || (( jobs > 64 )); then
    fail 'FIREMAGE_KERNEL_BUILD_JOBS must be between 1 and 64'
fi
compiler="${CC:-gcc}"
tools=("$compiler" make ld flex bison bc)
for tool in "${tools[@]}"; do
    command -v "$tool" >/dev/null || fail "Missing kernel build prerequisite: $tool"
done
toolchain="${TOOLCHAIN_IMAGE:-}"
if [[ -n "$toolchain" && ! "$toolchain" =~ .+@sha256:[a-f0-9]{64}$ ]]; then
    fail 'TOOLCHAIN_IMAGE must use an immutable image digest'
fi
[[ "${GITHUB_ACTIONS:-}" != true || -n "$toolchain" ]] || fail 'CI kernel builds require TOOLCHAIN_IMAGE provenance'
cache="$(realpath -m "${FIREMAGE_KERNEL_BUILD_DIR:-$root/target/hardware-kernel}")"
mkdir -p "$cache" "$output"
output="$(realpath "$output")"
exec 9>"$cache/build.lock"
flock 9
# A previous completion receipt must not survive a failed rebuild.
rm -f -- "$output/SHA256SUMS"

# Downloads keep a verified copy in the cache; a partial or mismatched file never replaces it.
download() {
    local url="$1" checksum="$2" destination="$3"
    if [[ -f "$destination" && "$(digest "$destination")" == "$checksum" ]]; then return; fi
    rm -f -- "$destination.partial"
    curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
        --connect-timeout 60 --retry 3 -o "$destination.partial" "$url"
    [[ "$(digest "$destination.partial")" == "$checksum" ]] \
        || { rm -f -- "$destination.partial"; fail "Checksum mismatch for $(basename "$destination")"; }
    mv -- "$destination.partial" "$destination"
}
source_sha="$(pin source_sha256)"
archive="$cache/linux-$version.tar.xz"
baseline="$cache/firecracker.config"
download "$(pin source_url)" "$source_sha" "$archive"
download "$(pin baseline_url)" "$(pin baseline_sha256)" "$baseline"
source="$cache/linux-$version"
marker="$source/.firemage-source-sha256"
if [[ ! -f "$marker" || "$(< "$marker")" != "$source_sha" ]]; then
    [[ ! -e "$source" ]] || fail 'Unverified kernel source directory; use a fresh kernel build directory'
    listing="$(tar -tJf "$archive")"
    while IFS= read -r entry; do
        [[ "$entry" == "linux-$version" || "$entry" == "linux-$version/"* ]] && [[ "/$entry/" != */../* ]] \
            || fail 'Unexpected kernel archive root'
    done <<< "$listing"
    extract="$(mktemp -d "$cache/extract-XXXXXX")"
    tar -xJf "$archive" -C "$extract" --no-same-owner --no-same-permissions
    printf '%s\n' "$source_sha" > "$extract/linux-$version/.firemage-source-sha256"
    mv -- "$extract/linux-$version" "$source"
    rmdir -- "$extract"
fi

objects="$cache/objects"
mkdir -p "$objects"
tool_versions='{}'
for tool in "${tools[@]}"; do
    tool_versions="$(jq -c --arg tool "$tool" --arg version "$("$tool" --version | head -n 1)" '. + {($tool): $version}' <<< "$tool_versions")"
done
toolchain_json="$([[ -n "$toolchain" ]] && jq -cn --arg value "$toolchain" '$value' || echo null)"
fingerprint="$(jq -cS -n --slurpfile source "$pins" --arg profile "$profile_sha" --arg recipe "$recipe_sha" \
    --argjson toolchain "$toolchain_json" --argjson tools "$tool_versions" \
    '{source: $source[0], profile: $profile, recipe: $recipe, toolchain: $toolchain, tools: $tools}')"
stamp="$objects/.firemage-build-inputs.json"
if [[ -n "$(ls -A "$objects")" ]] && { [[ ! -f "$stamp" ]] || [[ "$(jq -cS . "$stamp")" != "$fingerprint" ]]; }; then
    run make -C "$source" "O=$objects" ARCH=x86_64 clean
fi
printf '%s\n' "$fingerprint" > "$stamp"
export ARCH=x86_64 CC="$compiler" HOSTCC="$compiler" CROSS_COMPILE='' LLVM='' LD=ld HOSTLD=ld \
    KBUILD_BUILD_USER=firemage KBUILD_BUILD_HOST=builder KBUILD_BUILD_VERSION=1 \
    KBUILD_BUILD_TIMESTAMP='Thu Jan 1 00:00:00 UTC 1970' SOURCE_DATE_EPOCH=0
run bash "$source/scripts/kconfig/merge_config.sh" -m -O "$objects" "$baseline" "$profile"
make=(make -C "$source" "O=$objects" ARCH=x86_64 "CC=$compiler")
run "${make[@]}" olddefconfig

# Every profile option must hold in the final configuration, and nothing may be a module.
declare -A expected=()
while IFS= read -r line; do
    if [[ "$line" =~ ^(CONFIG_[A-Za-z0-9_]+)=(.*)$ ]]; then expected[${BASH_REMATCH[1]}]="${BASH_REMATCH[2]}"
    elif [[ "$line" =~ ^#\ (CONFIG_[A-Za-z0-9_]+)\ is\ not\ set$ ]]; then expected[${BASH_REMATCH[1]}]=n; fi
done < "$profile"
ensure_configuration() {
    local -A actual=()
    local line key failures=() modules=false
    while IFS= read -r line; do
        if [[ "$line" =~ ^(CONFIG_[A-Za-z0-9_]+)=(.*)$ ]]; then
            actual[${BASH_REMATCH[1]}]="${BASH_REMATCH[2]}"
            [[ "${BASH_REMATCH[2]}" != m ]] || modules=true
        elif [[ "$line" =~ ^#\ (CONFIG_[A-Za-z0-9_]+)\ is\ not\ set$ ]]; then actual[${BASH_REMATCH[1]}]=n; fi
    done < "$1"
    for key in "${!expected[@]}"; do
        [[ "${actual[$key]:-n}" == "${expected[$key]}" ]] \
            || failures+=("$key: expected ${expected[$key]}, got ${actual[$key]:-absent}")
    done
    if (( ${#failures[@]} )); then
        printf 'Hardware kernel configuration mismatch:\n' >&2
        printf '%s\n' "${failures[@]}" | LC_ALL=C sort >&2
        exit 1
    fi
    [[ "$modules" == false ]] || fail 'Hardware kernel must not depend on loadable modules'
}
ensure_configuration "$objects/.config"
run "${make[@]}" "-j$jobs" vmlinux
ensure_configuration "$objects/.config"
[[ "$(digest "$recipe")" == "$recipe_sha" && "$(digest "$profile")" == "$profile_sha" ]] \
    || fail 'Kernel build inputs changed during compilation; rebuild before publication'
kernel_release="$(< "$objects/include/config/kernel.release")"
[[ "$kernel_release" == "$version-firemage-hardware" ]] || fail "Unexpected kernel release: $kernel_release"
[[ "$(od -An -tx1 -N6 -- "$objects/vmlinux" | tr -d ' \n')" == 7f454c460201 \
    && "$(od -An -tx1 -j18 -N2 -- "$objects/vmlinux" | tr -d ' \n')" == 3e00 ]] \
    || fail 'Expected an uncompressed x86_64 ELF kernel'
(( $(stat -c %s -- "$objects/vmlinux") <= 128 * 1024 * 1024 )) || fail 'Hardware kernel exceeds kernel catalog size limit'
for pair in vmlinux:vmlinux .config:config; do
    cp -- "$objects/${pair%%:*}" "$output/${pair#*:}.partial"
    mv -- "$output/${pair#*:}.partial" "$output/${pair#*:}"
done
toolchain_digest="$([[ -n "$toolchain" ]] && jq -cn --arg value "${toolchain##*@}" '$value' || echo null)"
jq -S -n --arg release "$kernel_release" --arg revision "$(git -C "$root" rev-parse HEAD)" \
    --slurpfile source "$pins" --argjson toolchain "$toolchain_digest" --argjson tools "$tool_versions" \
    --arg recipe "$recipe_sha" --arg profile "$profile_sha" \
    --arg vmlinux "$(digest "$output/vmlinux")" --arg config "$(digest "$output/config")" \
    '{schema: 1, architecture: "x86_64", kernel_release: $release, repository_revision: $revision,
      source: $source[0], toolchain_digest: $toolchain, tools: $tools, recipe_sha256: $recipe,
      profile_sha256: $profile, files: {vmlinux: $vmlinux, config: $config}}' > "$output/build.json"
for name in vmlinux config build.json; do
    printf '%s  %s\n' "$(digest "$output/$name")" "$name"
done > "$output/SHA256SUMS"
echo "Hardware kernel: $output/vmlinux"
