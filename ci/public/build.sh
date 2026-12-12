#!/usr/bin/env bash
# Build the release binaries from crates.io and the public npm registry into target/public/: the web
# UI bundle, the static musl guest helper and the host binary that embeds both.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
# A dependency proxy in the caller's environment would replace the public registries.
while IFS= read -r name; do unset "$name"; done < <(compgen -e | grep -E '^CARGO_(REGISTRIES|SOURCE)_' || true)
unset npm_config_registry NPM_CONFIG_REGISTRY
target="$(realpath -m "${CARGO_TARGET_DIR:-$root/target}")"
output="$root/target/public"
guest_target=x86_64-unknown-linux-musl

want="$(awk '/^name = "wasm-bindgen"$/{found=1} found && /^version = /{gsub(/[",]/,"",$3);print $3;exit}' Cargo.lock)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')" || true
[[ -n "$want" && "${have:-}" == "$want" ]] \
    || { echo "build: wasm-bindgen CLI ${have:-missing} != Cargo.lock $want; run ci/public/tools.sh" >&2; exit 1; }

# The web UI, in the layout the host embeds and `just cargo-ui-build` writes.
cargo build --locked -p firemage-webui-app --profile wasm-release --target wasm32-unknown-unknown
mkdir -p dist
staging="$(mktemp -d "$root/dist/.webui.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
mkdir "$staging/assets"
wasm-bindgen --target web --out-dir "$staging" --out-name firemage \
    "$target/wasm32-unknown-unknown/wasm-release/firemage-webui-app.wasm"
cp webui/app/index.html "$staging/index.html"
cp -R webui/app/assets/. "$staging/assets/"
cp webui/app/bootstrap.js "$staging/bootstrap.js"
npm_config_registry=https://registry.npmjs.org/ RUM_SDK_CACHE="$target/rum-sdk" sh webui/provider-rum/fetch-rum-sdk.sh webui/provider-rum/rum-sdk.toml \
    "$staging/assets/vendor"
bash ci/webui/sync-output.sh "$staging" "$root/dist/webui"

# musl links its C runtime statically, so the guest runs in any guest root.
cargo build --locked --release --target "$guest_target" -p firemage-guest --bin firemage-guest
guest="$target/$guest_target/release/firemage-guest"
bash ci/build/validate-guest.sh "$guest"

FIREMAGE_GUEST_BIN_PATH="$guest" FIREMAGE_WEBUI_EMBED_DIR="$root/dist/webui" \
    cargo build --locked --release -p firemage-cli

rm -rf "$output"
mkdir -p "$output"
install -m 0755 "$target/release/firemage" "$output/firemage-linux-x86_64"
install -m 0755 "$guest" "$output/firemage-guest-linux-x86_64"
for asset in firemage-linux-x86_64 firemage-guest-linux-x86_64; do
    (cd "$output" && sha256sum "$asset" > "$asset.sha256")
done
ls -l "$output"
