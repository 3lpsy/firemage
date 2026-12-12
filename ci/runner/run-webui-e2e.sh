#!/usr/bin/env bash
# Browser journeys use the built UI and an isolated server, with no KVM dependency.
set -euo pipefail
if [[ -n "${FIREMAGE_E2E_BINARY:-}" ]]; then
    [[ -f "$FIREMAGE_E2E_BINARY" && -x "$FIREMAGE_E2E_BINARY" ]] \
        || { echo 'FIREMAGE_E2E_BINARY must be an executable file.' >&2; exit 2; }
    FIREMAGE_E2E_BINARY="$(realpath "$FIREMAGE_E2E_BINARY")"
    export FIREMAGE_E2E_BINARY
else
    bash ci/webui/build.sh
    export FIREMAGE_WEBUI_EMBED_DIR="$PWD/dist/webui"
    bash ci/build/cargo.sh build -p firemage-cli
    export FIREMAGE_E2E_BINARY="${CARGO_TARGET_DIR:-$PWD/target}/debug/firemage"
fi
results="${FIREMAGE_CI_RESULTS_DIR:-}"
if [[ -z "$results" ]]; then
    mkdir -p "$PWD/target/e2e-results"
    results="$(mktemp -d "$PWD/target/e2e-results/run.XXXXXX")"
fi
export FIREMAGE_E2E_SCREENSHOT_DIR="$results/screenshots"
mkdir -p "$FIREMAGE_E2E_SCREENSHOT_DIR"
exec bash ci/build/cargo.sh nextest run -p firemage-webui-e2e \
    --profile "${NEXTEST_PROFILE:-default}" --run-ignored ignored-only --test-threads 1 --no-fail-fast
