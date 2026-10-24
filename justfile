set dotenv-load := true
set dotenv-path := ".env"
set dotenv-required := true
set positional-arguments := true
export CARGO_TARGET_DIR := env("FIREMAGE_CARGO_TARGET_DIR", justfile_directory() / "target")

default:
    @just --list

# Run a focused Cargo command with the configured dependency proxy.
cargo *args:
    bash ci/build/cargo.sh "$@"

docker-cargo *args:
    bash ci/build/docker.sh recipe dev cargo "$@"

check:
    bash ci/build/cargo.sh check --workspace --all-targets

build:
    bash ci/build/cargo.sh build --workspace

guest-build:
    bash ci/build/guest.sh

release: ui-build
    FIREMAGE_WEBUI_EMBED_DIR="$PWD/dist/webui" bash ci/build/cargo.sh build --locked --release -p firemage

test: test-crates test-webui test-doc

fmt:
    cargo fmt --all

lint:
    bash ci/build/cargo.sh clippy --workspace --all-targets -- -D warnings

fmt-check:
    cargo fmt --all -- --check

clippy: lint

test-crates:
    bash ci/runner/test-packages.sh crates

test-doc:
    bash ci/build/cargo.sh test --workspace --doc

build-release: release

check-all: fmt-check clippy check ui-check test-crates test-webui test-doc test-infra-command test-ci test-docker test-fj

verify: check-all

run *args:
    bash ci/build/cargo.sh run -p firemage -- "$@"

# Run the selected prebuilt binary without invoking Cargo.
test-cli-binary:
    FIREMAGE_TEST_BINARY="${FIREMAGE_TEST_BINARY:-$PWD/dist/firemage}" python3 crates/tests-infra/scripts/test-cli.py

# Real CLI, HTTPS and terminal login. Needs Python 3 and OpenSSL, no KVM.
test-cli: build
    python3 crates/tests-infra/scripts/test-cli.py

# Build the shared Rust/chef toolchain from the configured base image.
docker-toolchain:
    bash ci/build/docker.sh toolchain

# Build dependencies with cargo-chef, reuse target/podman, export dist/firemage.
docker-build:
    bash ci/build/docker.sh recipe dev build

docker-release:
    bash ci/build/docker.sh recipe release release

docker-check:
    bash ci/build/docker.sh recipe dev check

docker-test:
    bash ci/build/docker.sh recipe dev test

docker-test-cli:
    bash ci/build/docker.sh recipe dev test-cli

docker-fmt:
    bash ci/build/docker.sh recipe dev fmt

docker-lint:
    bash ci/build/docker.sh recipe dev lint

docker-verify:
    bash ci/build/docker.sh recipe dev verify

# Run Firemage in the development container, forwarding application arguments.
docker-run *args:
    bash ci/build/docker.sh recipe dev run "$@"

# Validate container command contracts without a container daemon.
test-docker:
    python3 ci/tests/test-docker.py
    python3 ci/tests/test-webui-build.py
    python3 ci/tests/test-cargo-config.py
    python3 ci/tests/test-guest-build.py
    python3 ci/tests/test-prebuilt-e2e.py

# Forgejo guest entrypoints. CI creates an empty .env and supplies variables.
ci-sync-workdir:
    bash ci/internal/runner/ci-workdir.sh

ci-setup:
    bash ci/internal/runner/ci-setup.sh

ci-host-check binary="":
    bash ci/internal/runner/ci-host-check.sh "$1"

ci-task task="verify":
    bash ci/internal/task/ci-task.sh "$1"

# Dispatch against an explicit revision using the authenticated Forgejo CLI.
ci-dispatch task="verify" candidate="" ref="master":
    bash ci/internal/task/ci-dispatch.sh "$1" "$2" "$3"

ci-warm ref="master":
    just ci-workflow flanforge.yml "$1"

ci-runs workflow="ci-task.yml" job="":
    just fj-runs "$1" "$2"

# Validate CI argument handling without allocating a guest.
test-ci:
    python3 ci/tests/test-sccache.py
    @if [[ -f ci/internal/tests/run.sh ]]; then bash ci/internal/tests/run.sh; else echo 'Private CI checks are not included in this source snapshot.'; fi

test-mirror:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ ! -f ci/internal/tests/test-mirror-snapshot.py ]]; then
        echo 'Private mirror checks are not included in this source snapshot.'
        exit 0
    fi
    python3 ci/internal/tests/test-mirror-snapshot.py
    node --test ci/internal/tests/test-mirror-release.mjs

# Build and publish a toolchain with the local container engine.
docker-toolchain-publish:
    bash ci/build/toolchain.sh publish

ci-toolchain ref="master":
    just ci-workflow toolchain.yml "$1"

ci-workflow workflow ref="master" inputs="{}":
    @bash ci/internal/fj.sh dispatch "$1" "$2" "$3"

fj-runs workflow job="":
    @bash ci/internal/fj.sh runs "$1" "$2"

fj-run-latest workflow:
    @bash ci/internal/fj.sh run-latest "$1"

# Delete older published release objects/assets, keeping one production release and one prerelease.
fj-purge-releases *args:
    @bash ci/internal/fj.sh purge-releases "$@"

fj-run-wait workflow job since poll="30" tries="240":
    @bash ci/internal/fj.sh run-wait "$1" "$2" "$3" "$4" "$5"

fj-ci-issues state="open":
    @bash ci/internal/fj.sh issues "$1"

fj-issue-for-run run:
    @bash ci/internal/fj.sh issue-for-run "$1"

fj-issue number:
    @bash ci/internal/fj.sh issue "$1"

fj-issue-artifacts number dest="":
    @bash ci/internal/fj.sh issue-artifacts "$1" "$2"

fj-issue-close number comment:
    @bash ci/internal/fj.sh issue-close "$1" "$2"

_fj-api method path:
    @bash ci/internal/fj.sh api "$1" "$2"

# Check Forgejo helper behavior without contacting the service.
test-fj:
    @if [[ -f ci/internal/tests/test-fj.py && -f ci/internal/fj.sh ]]; then python3 ci/internal/tests/test-fj.py; else echo 'Private Forgejo checks are not included in this source snapshot.'; fi

ci-check:
    bash ci/internal/task/ci-tag.sh check

ci-clippy:
    bash ci/internal/task/ci-tag.sh clippy

ci-test-crates:
    bash ci/internal/task/ci-tag.sh test-crates

ci-tagged-release candidate="":
    bash ci/internal/task/ci-tag.sh release "$1"

# Full build and all standard gates; prints an exact candidate identifier.
ci-build ref="master":
    just ci-workflow ci-build.yml "$1"

ci-release tag="" candidate="":
    #!/usr/bin/env bash
    set -euo pipefail
    tag="$1"
    if [[ -z "$tag" ]]; then
        version="$(sed -n '/^\[workspace.package\]/,/^\[/p' Cargo.toml | sed -n 's/^version = "\([^"]*\)"/\1/p' | head -n1)"
        tag="v$version"
    fi
    [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
    inputs="$(jq -nc --arg candidate "$2" '{candidate: $candidate}')"
    just ci-workflow release.yml "$tag" "$inputs"

ci-test-tier tier="check-all":
    bash ci/docker/testing/run-tests.sh "$1"

ci-release-download tag="":
    bash ci/internal/release/download-release.sh "$1"

docker-build-release: docker-release

docker-check-all: docker-verify

docker-clippy: docker-lint

docker-test-crates:
    bash ci/build/docker.sh recipe dev test-crates

docker-test-doc:
    bash ci/build/docker.sh recipe dev test-doc

docker-fmt-check:
    bash ci/build/docker.sh recipe dev fmt-check

docker-ci-check: docker-check

docker-ci-test-crates: docker-test-crates

docker-ci-clippy: docker-clippy

docker-ci-check-all: docker-check-all

docker-ci-build-release: docker-build-release

# Real infrastructure tests run on a prepared FlanForge host.
test-compose:
    bash ci/tests/test-compose.sh

test-firecracker:
    sudo -n python3 crates/tests-infra/scripts/test-firecracker.py

test-vm:
    sudo -n env FIREMAGE_TEST_BINARY="${FIREMAGE_TEST_BINARY:-$PWD/dist/firemage}" FIREMAGE_GUEST_BIN_PATH="${FIREMAGE_GUEST_BIN_PATH:-$(bash ci/build/guest.sh)}" FIREMAGE_CI_RESULTS_DIR="${FIREMAGE_CI_RESULTS_DIR:-$PWD/target/vm-results}" python3 crates/tests-infra/scripts/test-vm.py

# Render UI proposals for review before implementing components.
design-render:
    bash ci/internal/design/render.sh

infra-runner-build:
    bash ci/build/cargo.sh build --locked --release -p firemage-tests-infra

tests-infra *args:
    FIREMAGE_GUEST_BIN_PATH="${FIREMAGE_GUEST_BIN_PATH:-$(bash ci/build/guest.sh)}" bash ci/build/cargo.sh run -p firemage-tests-infra -- "$@"

ui-build:
    bash ci/webui/build.sh

ui-check:
    bash ci/build/cargo.sh check -p firemage-webui-app --target wasm32-unknown-unknown

test-webui:
    node --test webui/component-controls/tests/clipboard.mjs webui/component-controls/tests/terminal_interaction.mjs webui/view-web-shell/tests/input.mjs
    bash ci/runner/test-packages.sh webui

test-infra-command:
    bash ci/build/cargo.sh test --locked -p firemage-tests-infra --test command

test-e2e:
    bash ci/runner/run-webui-e2e.sh

ci-test-webui:
    bash ci/internal/task/ci-tag.sh test-webui

ci-test-e2e:
    bash ci/internal/task/ci-tag.sh test-e2e

ci-mirror ref="master":
    just ci-workflow mirror.yml "$1"

ci-mirror-publish-release ref="master":
    just ci-workflow mirror-publish-release.yml "$1"

ci-storage-publish tag ref="master":
    #!/usr/bin/env bash
    set -euo pipefail
    [[ "$1" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 2
    inputs="$(jq -nc --arg tag "$1" '{tag: $tag}')"
    just ci-workflow storage-publish.yml "$2" "$inputs"

docker-ui-build:
    bash ci/build/docker.sh recipe release ui-build

docker-ui-check:
    bash ci/build/docker.sh recipe dev ui-check

docker-test-webui:
    bash ci/build/docker.sh recipe dev test-webui

docker-test-e2e:
    bash ci/build/docker.sh recipe dev test-e2e

docker-test-infra-command:
    bash ci/build/docker.sh recipe dev test-infra-command

docker-infra-runner-build:
    bash ci/build/docker.sh recipe release infra-runner-build
