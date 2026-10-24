#!/usr/bin/env bash
# Build static acceptance clients and the production USB/IP worker probe.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
output="${1:?usage: hardware-ble.sh OUTPUT_DIR}"
mkdir -p "$output"
output="$(realpath "$output")"
build_dir="${FIREMAGE_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$root/target}}/hardware-fixture-build"
target=x86_64-unknown-linux-gnu
cd "$root"
if [[ ! -f "$(cc -print-file-name=libc.a)" ]]; then
    echo 'Static hardware fixtures require the host static libc package.' >&2
    exit 1
fi
CARGO_TARGET_DIR="$build_dir" FIREMAGE_BUILDING_GUEST=1 \
    CARGO_ENCODED_RUSTFLAGS=$'-C\x1ftarget-feature=+crt-static' RUSTFLAGS='-C target-feature=+crt-static' \
    bash ci/build/cargo.sh build --locked --release --target "$target" \
    -p firemage-tests-hardware --bin firemage-test-ble --bin firemage-test-bluez --bin firemage-test-usbip >&2
for binary in firemage-test-ble firemage-test-bluez firemage-test-usbip; do
    candidate="$build_dir/$target/release/$binary"
    python3 ci/build/validate-guest.py "$candidate"
    install -m 0755 "$candidate" "$output/$binary"
done
