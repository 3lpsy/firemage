#!/usr/bin/env bash
set -euo pipefail
want="$(awk '/^name = "wasm-bindgen"$/{found=1} found && /^version = /{gsub(/[",]/,"",$3);print $3;exit}' Cargo.lock)"
have="$(wasm-bindgen --version | awk '{print $2}')"
[[ -n "$want" && "$have" == "$want" ]] || { echo "wasm-bindgen CLI must match Cargo.lock ($want); found $have" >&2; exit 1; }
bash ci/build/cargo.sh build --locked -p firemage-webui-app --profile wasm-release --target wasm32-unknown-unknown
mkdir -p dist
staging="$(mktemp -d "$PWD/dist/.webui.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
mkdir "$staging/assets"
wasm-bindgen --target web --out-dir "$staging" --out-name firemage \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm-release/firemage-webui-app.wasm"
cp webui/app/index.html "$staging/index.html"
cp -R webui/app/assets/. "$staging/assets/"
cp webui/app/bootstrap.js "$staging/bootstrap.js"
python3 ci/webui/sync-output.py "$staging" "$PWD/dist/webui"
