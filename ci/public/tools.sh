#!/usr/bin/env bash
# Install what build.sh needs beyond Cargo: the WASM and static musl targets and the wasm-bindgen CLI
# that matches Cargo.lock, all from upstream (rustup and crates.io).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
# Public tools come from crates.io, never from a dependency proxy set in the caller's environment.
while IFS= read -r name; do unset "$name"; done < <(compgen -e | grep -E '^CARGO_(REGISTRIES|SOURCE)_' || true)

for target in wasm32-unknown-unknown x86_64-unknown-linux-musl; do
    if command -v rustup >/dev/null 2>&1; then
        rustup target add "$target"
    elif [[ ! -d "$(rustc --print sysroot)/lib/rustlib/$target" ]]; then
        echo "tools: the $target standard library is missing; install rustup from https://rustup.rs" >&2
        exit 1
    fi
done

want="$(awk '/^name = "wasm-bindgen"$/{found=1} found && /^version = /{gsub(/[",]/,"",$3);print $3;exit}' Cargo.lock)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')" || true
if [[ "${have:-}" != "$want" ]]; then
    cargo install --locked wasm-bindgen-cli --version "$want"
fi
