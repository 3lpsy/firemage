#!/usr/bin/env bash
# Embed the exact clients exercised by privileged acceptance in its runner.
set -euo pipefail
clients="$PWD/dist/hardware-clients"
if [[ -z "${FIREMAGE_GUEST_BIN_PATH:-}" ]]; then
    FIREMAGE_GUEST_BIN_PATH="$(bash ci/build/guest.sh)"
    export FIREMAGE_GUEST_BIN_PATH
fi
bash ci/fixtures/hardware/build-ios.sh "$clients"
bash ci/build/hardware-ble.sh "$clients"
bash ci/fixtures/hardware/package.sh "$clients" "$clients" "$PWD/dist/hardware-fixtures.tar.gz"
