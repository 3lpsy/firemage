#!/usr/bin/env bash
set -euo pipefail
proxy_index="${DEPENDENCY_INDEX:-${CARGO_REGISTRIES_CHILLED_PROXY_INDEX:-}}"
# The index lands in a quoted --config value, so quotes, backslashes and whitespace are refused.
if [[ "$proxy_index" != sparse+https://*/ || "$proxy_index" == *[\"\\[:space:][:cntrl:]]* ]]; then
    echo 'Set DEPENDENCY_INDEX to the HTTPS sparse index of your dependency proxy.' >&2
    exit 1
fi
# Tool installation and WASM builds do not consume the native guest bundle.
if [[ "${FIREMAGE_BUILDING_GUEST:-}" != 1 && -f crates/guest/Cargo.toml ]]; then
    guest_needed=false
    case "${1:-}" in build|check|clippy|test|run|nextest|rustc|doc) guest_needed=true ;; esac
    packages=0
    packages_without_guest=0
    previous=''
    workspace=false
    for argument in "$@"; do
        case "$argument" in wasm32-*|--target=wasm32-*) guest_needed=false ;; --workspace) workspace=true ;; esac
        if [[ "$previous" == -p || "$previous" == --package ]]; then
            packages=$((packages + 1))
            case "$argument" in firemage-guest|firemage-guest-control|firemage-guest-session|firemage-guest-workload|firemage-guest-network|firemage-guest-protocol|firemage-guest-control-protocol|firemage-mount-bench|firemage-bench|firemage-acceptance|firemage-test-host|firemage-webui-e2e) packages_without_guest=$((packages_without_guest + 1)) ;; esac
        fi
        previous="$argument"
    done
    if [[ "$workspace" == false ]] && (( packages > 0 && packages == packages_without_guest )); then guest_needed=false; fi
    if [[ "$guest_needed" == true && -z "${FIREMAGE_GUEST_BIN_PATH:-}" ]]; then
        FIREMAGE_GUEST_BIN_PATH="$(bash ci/build/guest.sh)"
        export FIREMAGE_GUEST_BIN_PATH
    fi
fi

# Records the [source.<name>] registries of one Cargo config file or inline --config value, in
# order, so a source that already names the proxy is reused instead of defined twice.
declare -A source_registry=() source_replaced=()
source_order=()
scan_config() {
    local section='' line name key value
    while IFS= read -r line || [[ -n "$line" ]]; do
        line="${line%%#*}"
        if [[ "$line" =~ ^[[:space:]]*\[(.*)\][[:space:]]*$ ]]; then
            section="${BASH_REMATCH[1]//[[:space:]\"]/}"
            continue
        fi
        if [[ "$section" == source.* && "$line" =~ ^[[:space:]]*([a-z-]+)[[:space:]]*=[[:space:]]*\"([^\"]*)\"[[:space:]]*$ ]]; then
            name="${section#source.}" key="${BASH_REMATCH[1]}" value="${BASH_REMATCH[2]}"
        elif [[ -z "$section" && "$line" =~ ^[[:space:]]*source\.\"?([A-Za-z0-9_-]+)\"?\.([a-z-]+)[[:space:]]*=[[:space:]]*\"([^\"]*)\"[[:space:]]*$ ]]; then
            name="${BASH_REMATCH[1]}" key="${BASH_REMATCH[2]}" value="${BASH_REMATCH[3]}"
        else
            continue
        fi
        [[ -v "source_registry[$name]" || -v "source_replaced[$name]" ]] || source_order+=("$name")
        case "$key" in
            registry) source_registry[$name]="$value" ;;
            replace-with) source_replaced[$name]="$value" ;;
        esac
    done
}
# Cargo's own lookup order: CARGO_HOME, then .cargo from the filesystem root down, then --config.
proxy_source() {
    local path option previous='' name directory
    local -a directories=("$(realpath -m "${CARGO_HOME:-$HOME/.cargo}")") ancestors=()
    path="$(pwd -P)"
    ancestors=("$path")
    while [[ "$path" != / ]]; do path="$(dirname "$path")"; ancestors=("$path" "${ancestors[@]}"); done
    for path in "${ancestors[@]}"; do directories+=("${path%/}/.cargo"); done
    for directory in "${directories[@]}"; do
        path="$directory/config"
        [[ -f "$path" ]] || path="$directory/config.toml"
        if [[ -f "$path" ]]; then scan_config < "$path"; fi
    done
    for option in "$@"; do
        if [[ "$previous" == --config ]]; then option="--config=$option"; fi
        previous="$option"
        [[ "$option" == --config=* ]] || continue
        option="${option#--config=}"
        if [[ "$option" == *=* ]]; then scan_config <<< "$option"; elif [[ -f "$option" ]]; then scan_config < "$option"; fi
    done
    for name in "${source_order[@]}"; do
        if [[ "${source_registry[$name]:-}" == "$proxy_index" && -z "${source_replaced[$name]:-}" \
            && "$name" =~ ^[A-Za-z0-9_-]+$ ]]; then
            printf '%s\n' "$name"
            return
        fi
    done
    printf 'firemage-proxy\n'
}
source_name="$(proxy_source "$@")"
cargo=(cargo --config "source.crates-io.replace-with=\"$source_name\"" --config "source.\"$source_name\".registry=\"$proxy_index\"")

is_release_build() {
    [[ "${1:-}" == build ]] || return 1
    local previous='' argument
    for argument in "$@"; do
        case "$argument" in --release|--profile=release|--profile=wasm-release) return 0 ;; esac
        if [[ "$previous" == --profile && ( "$argument" == release || "$argument" == wasm-release ) ]]; then return 0; fi
        previous="$argument"
    done
    return 1
}
# Development builds use sccache when it is installed, with one cache and server per project.
if ! is_release_build "$@"; then
    if [[ -z "${RUSTC_WRAPPER:-}" ]] && command -v sccache >/dev/null 2>&1; then
        export RUSTC_WRAPPER=sccache
        export SCCACHE_DIR="${FORGE_CI_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/forge-ci/firemage}/sccache"
        export SCCACHE_CACHE_SIZE="${FORGE_CI_CACHE_SIZE:-10G}"
        export SCCACHE_SERVER_UDS="$SCCACHE_DIR/server.sock"
        mkdir -p "$SCCACHE_DIR"
    fi
    exec "${cargo[@]}" "$@"
fi

# Release builds map local paths to fixed names; fetch first so every registry root exists.
fetch=(fetch --locked)
arguments=("${@:2}")
for (( index = 0; index < ${#arguments[@]}; index++ )); do
    case "${arguments[index]}" in
        --manifest-path|--target|--config)
            (( index + 1 < ${#arguments[@]} )) || { echo "Missing value for ${arguments[index]}" >&2; exit 2; }
            fetch+=("${arguments[index]}" "${arguments[index + 1]}")
            index=$((index + 1)) ;;
        --offline|--frozen|--manifest-path=*|--target=*|--config=*) fetch+=("${arguments[index]}") ;;
    esac
done
"${cargo[@]}" "${fetch[@]}"

root="$(pwd -P)"
home="$(realpath -m "${CARGO_HOME:-$HOME/.cargo}")"
declare -A mappings=(
    ["$root"]=/src/firemage
    ["$home"]=/cargo
    ["$(realpath -m "${CARGO_TARGET_DIR:-$root/target}")"]=/target
)
for directory in "$home"/registry/src/*; do
    if [[ -d "$directory" ]]; then mappings["$(realpath "$directory")"]=/cargo/registry/src; fi
done
for directory in "$home"/git/checkouts/*; do
    if [[ -d "$directory" ]]; then mappings["$(realpath "$directory")"]=/cargo/git; fi
done
# Rust uses the last matching prefix, so the longest (most specific) roots come last.
prefixes=()
while IFS=$'\t' read -r _ source; do
    prefixes+=("$source=${mappings[$source]}")
done < <(for source in "${!mappings[@]}"; do printf '%d\t%s\n' "${#source}" "$source"; done \
    | LC_ALL=C sort -t $'\t' -k1,1n -k2,2)

flags=()
if [[ -v CARGO_ENCODED_RUSTFLAGS ]]; then
    encoded="$CARGO_ENCODED_RUSTFLAGS"
    while [[ -n "$encoded" ]]; do
        part="${encoded%%$'\x1f'*}"
        [[ -z "$part" ]] || flags+=("$part")
        if [[ "$encoded" == *$'\x1f'* ]]; then encoded="${encoded#*$'\x1f'}"; else encoded=''; fi
    done
else
    read -ra flags <<< "${RUSTFLAGS:-}"
fi
for prefix in "${prefixes[@]}"; do flags+=("--remap-path-prefix=$prefix"); done
CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; printf '%s' "${flags[*]}")"
export CARGO_ENCODED_RUSTFLAGS
unset RUSTFLAGS
for name in CFLAGS CXXFLAGS; do
    words=()
    if [[ -n "${CC_SHELL_ESCAPED_FLAGS:-}" ]]; then
        mapfile -d '' -t words < <(printf '%s' "${!name:-}" | xargs -r printf '%s\0')
    else
        read -ra words <<< "${!name:-}"
    fi
    for prefix in "${prefixes[@]}"; do words+=("-ffile-prefix-map=$prefix"); done
    printf -v joined '%q ' "${words[@]}"
    export "$name=${joined% }"
done
export CC_SHELL_ESCAPED_FLAGS=1
exec "${cargo[@]}" "$@"
