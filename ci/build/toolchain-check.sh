#!/usr/bin/env bash
set -euo pipefail
test -f "$(cc -print-file-name=libc.a)"
cargo --version
cargo fmt --version
cargo clippy --version
cargo chef --version
cargo nextest --version
sccache --version
just --version
python3 --version
python3 -c 'import yaml'
skopeo --version
go version
dbus-daemon --version
bwrap --version
node --version
jq --version
wasm-bindgen --version
chromedriver --version
command -v chromium-browser || command -v chromium
test -d "$(rustc --print target-libdir --target wasm32-unknown-unknown)"
cache_probe="$(mktemp "${CARGO_HOME:?missing Cargo home}/.write-check.XXXXXX")"
rm -- "$cache_probe"
# Credential protocol fixtures run these from the image; credential-test-tools.sh checks the same paths.
test -x /usr/bin/ssh
test -x /usr/bin/ssh-agent
test -x /usr/bin/ssh-keygen
test -x /usr/sbin/sshd
test -x /usr/sbin/useradd
