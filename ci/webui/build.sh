#!/usr/bin/env bash
# Packages the compiled web UI into dist/webui (release) or dist-preview/ (--preview).
set -euo pipefail
profile="wasm-release"
out_dir="$PWD/dist/webui"
fetch_rum=1
if [[ $# -eq 1 && ( "$1" == "--preview" || "$1" == "preview" ) ]]; then
    profile="wasm-preview"
    out_dir="$PWD/dist-preview"
    fetch_rum=0
elif [[ $# -ne 0 ]]; then
    echo "usage: ci/webui/build.sh [--preview]" >&2
    exit 1
fi
want="$(awk '/^name = "wasm-bindgen"$/{found=1} found && /^version = /{gsub(/[",]/,"",$3);print $3;exit}' Cargo.lock)"
have="$(wasm-bindgen --version | awk '{print $2}')"
[[ -n "$want" && "$have" == "$want" ]] || { echo "wasm-bindgen CLI must match Cargo.lock ($want); found $have" >&2; exit 1; }
bash ci/build/cargo.sh build --locked -p firemage-webui-app --profile "$profile" --target wasm32-unknown-unknown
staging="$(mktemp -d "$PWD/.webui-staging.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
mkdir "$staging/assets"
wasm-bindgen --target web --out-dir "$staging" --out-name firemage \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/${profile}/firemage-webui-app.wasm"
cp webui/app/index.html "$staging/index.html"
cp -R webui/app/assets/. "$staging/assets/"
if [[ "$fetch_rum" -eq 1 ]]; then
    # The pinned RUM SDK beside the vendored xterm, checked and never committed; npm_config_registry names the proxy.
    RUM_SDK_CACHE="${CARGO_TARGET_DIR:-target}/rum-sdk" sh webui/provider-rum/fetch-rum-sdk.sh webui/provider-rum/rum-sdk.toml "$staging/assets/vendor"
fi
cp webui/app/bootstrap.js "$staging/bootstrap.js"
bash ci/webui/sync-output.sh "$staging" "$out_dir"
