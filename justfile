# Firemage task runner. The first segment of every name says what runs: cargo-* Cargo, node-* Node,
# image-* the container engine, git-* git, host-* the FlanForge guest's host, fc-* forge-ci, fc-fj-* the
# Forgejo API, public-* the public scripts, docker-<prefix>-* that recipe in the toolchain image.
# Settings come from the shell; only the shared fc-fj-* recipes read Forgejo names from .env.
import? '.forgejo/forge-ci.just'

set positional-arguments

export CARGO_TARGET_DIR := env("FIREMAGE_CARGO_TARGET_DIR", env("CARGO_TARGET_DIR", justfile_directory() / "target"))

default:
    @just --list

# Forge checkouts confirm the dependency proxy before building; public snapshots have no such check.
_dependency-preflight:
    @if [ -f ci/internal/dependency-preflight.sh ]; then sh ci/internal/dependency-preflight.sh; fi

# Run a focused Cargo command with the configured dependency proxy.
[group('cargo')]
cargo *args: _dependency-preflight
    bash ci/build/cargo.sh "$@"

[group('cargo')]
cargo-fmt:
    cargo fmt --all

[group('cargo')]
cargo-fmt-check:
    cargo fmt --all -- --check

# Clippy covers check.
[group('cargo')]
cargo-clippy: _dependency-preflight
    bash ci/build/cargo.sh clippy --workspace --all-targets -- -D warnings

[group('cargo')]
cargo-test: cargo-test-crates cargo-test-webui

[group('cargo')]
cargo-build: _dependency-preflight
    bash ci/build/cargo.sh build --workspace

# Run before pushing with node-test-webui and node-test-ci: the Cargo gates and benchmark tests.
[group('cargo')]
cargo-check: cargo-fmt-check cargo-clippy cargo-ui-check cargo-test cargo-test-bench

[group('cargo')]
cargo-guest-build: _dependency-preflight
    bash ci/build/guest.sh

# The release binary with the embedded web UI.
[group('cargo')]
cargo-build-release: _dependency-preflight cargo-ui-build
    FIREMAGE_WEBUI_EMBED_DIR="$PWD/dist/webui" bash ci/build/cargo.sh build --locked --release -p firemage-cli

[group('cargo')]
cargo-run *args: _dependency-preflight
    bash ci/build/cargo.sh run -p firemage-cli -- "$@"

[group('cargo')]
cargo-test-crates: _dependency-preflight
    bash ci/runner/test-packages.sh crates

# The web UI crates' host tests; node-test-webui covers their scripts.
[group('cargo')]
cargo-test-webui: _dependency-preflight
    bash ci/runner/test-packages.sh webui

# The benchmark is no default member, so the crates gate skips it; its unit tests run here.
[group('cargo')]
cargo-test-bench: _dependency-preflight
    bash ci/build/cargo.sh test --locked -p firemage-bench

[group('cargo')]
cargo-e2e: _dependency-preflight
    bash ci/runner/run-webui-e2e.sh

[group('cargo')]
cargo-ui-build: _dependency-preflight
    bash ci/webui/build.sh

# Fast incremental web bundle into dist-preview/ for local previews and screenshot captures.
[group('cargo')]
cargo-ui-build-preview: _dependency-preflight
    bash ci/webui/build.sh --preview

[group('cargo')]
cargo-ui-check: _dependency-preflight
    bash ci/build/cargo.sh check -p firemage-webui-app --target wasm32-unknown-unknown

# Verifies downloaded shard reports against their bundle manifest and writes one index.
[group('cargo')]
cargo-bench-aggregate manifest output *reports: _dependency-preflight
    bash ci/build/cargo.sh run --locked --release -p firemage-bench -- aggregate --manifest "$1" --output "$2" "${@:3}"

[group('node')]
node-test-webui:
    node --test webui/component-controls/tests/clipboard.mjs webui/component-controls/tests/terminal_interaction.mjs webui/component-web-shell/tests/input.mjs webui/provider-rum/tests/rum.test.mjs

# Validate CI argument handling without allocating a guest.
[group('node')]
node-test-ci:
    @if [ -d ci/internal/tests ]; then node --test ci/internal/tests/test-*.mjs; else echo 'Private CI checks are not included in this source snapshot.'; fi

# The Compose deployment check the warm FlanForge image runs.
[group('image')]
image-test-compose:
    bash ci/tests/test-compose.sh

# FlanForge guest entrypoints; CI supplies their variables.
[group('git')]
git-sync-workdir:
    bash ci/internal/runner/ci-workdir.sh

[group('host')]
host-setup:
    bash ci/internal/runner/ci-setup.sh

[group('host')]
host-check binary="":
    bash ci/internal/runner/ci-host-check.sh "$1"

# A signed release's verified CLI (latest, or vX.Y.Z) into dist/firemage; needs STORAGE_ENDPOINT.
[group('fc')]
fc-release-download tag="":
    #!/usr/bin/env bash
    set -euo pipefail
    rm -rf dist/release
    forge-ci release fetch firemage --public-key crates/update/release-public-key.pem ${1:+--tag "$1"} \
        --only 'firemage-linux-v{version}-x86_64' --output dist/release
    install -m 0755 dist/release/firemage-linux-v*-x86_64 dist/firemage

# One benchmark shard, or one case of it, on a disposable VM; a full matrix is one dispatch per shard.
[group('fc')]
fc-fj-bench shard case="" mode="acceptance" revision="candidate":
    just fc-fj-dispatch ci-bench.yml master --input "selection=$1" --input "case=$2" --input "mode=$3" --input "revision=$4"

# The toolchain image's twins of the cargo-* recipes; its builds land in target/docker.
[group('docker-cargo')]
docker-cargo *args:
    just _docker cargo "$@"

[group('docker-cargo')]
docker-cargo-fmt:
    just _docker cargo-fmt

[group('docker-cargo')]
docker-cargo-build:
    just _docker cargo-build

[group('docker-cargo')]
docker-cargo-build-release:
    just _docker cargo-build-release

[group('docker-cargo')]
docker-cargo-test-crates:
    just _docker cargo-test-crates

[group('docker-cargo')]
docker-cargo-test-webui:
    just _docker cargo-test-webui

[group('docker-cargo')]
docker-cargo-e2e:
    just _docker cargo-e2e

[group('docker-cargo')]
docker-cargo-ui-check:
    just _docker cargo-ui-check

[group('docker-cargo')]
docker-cargo-ui-build:
    just _docker cargo-ui-build

# Runs the CLI in the toolchain image, forwarding its arguments.
[group('docker-cargo')]
docker-cargo-run *args:
    just _docker cargo-run "$@"

# Public builds with upstream tools only (ci/public/README.md); outputs land in target/public/.
[group('public')]
public-tools:
    bash ci/public/tools.sh

[group('public')]
public-build:
    bash ci/public/build.sh
