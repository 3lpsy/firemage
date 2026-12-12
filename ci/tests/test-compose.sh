#!/usr/bin/env bash
# Exercise rootless Compose startup, HTTP port forwarding, bind mounts, and teardown.
set -euo pipefail
export PODMAN_COMPOSE_PROVIDER=podman-compose
export FIREMAGE_CI_CONTAINER_IMAGE
FIREMAGE_CI_CONTAINER_IMAGE="$(cat /opt/firemage/fixtures/container-image)"
mkdir -p target
scratch="$(mktemp -d "$PWD/target/compose.XXXXXX")"
export FIREMAGE_CI_COMPOSE_DIR="$scratch"
# A loopback port nothing answers on, below the ephemeral range so no outgoing connection takes it.
export FIREMAGE_CI_COMPOSE_PORT=
for _ in {1..100}; do
    port=$((20000 + RANDOM % 10000))
    if ! (: <>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then FIREMAGE_CI_COMPOSE_PORT=$port; break; fi
done
[[ -n "$FIREMAGE_CI_COMPOSE_PORT" ]] || { echo 'No free loopback port for Compose' >&2; exit 1; }
project="firemage-ci-${FIREMAGE_CI_COMPOSE_PORT}"
compose=(podman compose -p "$project" -f ci/docker/testing/compose/compose.yml)
cleanup() {
    status=$?
    "${compose[@]}" logs || true
    if ! "${compose[@]}" down --volumes --remove-orphans; then status=1; fi
    rm -rf -- "$scratch"
    return "$status"
}
trap cleanup EXIT
printf 'compose-mounted-data\n' > "$scratch/input"
"${compose[@]}" version
"${compose[@]}" up --detach
ready=0
for _ in {1..60}; do
    if [[ "$(curl -fsS --max-time 1 "http://127.0.0.1:$FIREMAGE_CI_COMPOSE_PORT" 2>/dev/null)" == compose-ready ]]; then
        ready=1
        break
    fi
    sleep 0.5
done
(( ready )) || { echo 'Compose HTTP service did not become ready' >&2; exit 1; }
cmp "$scratch/input" "$scratch/output"
printf 'Compose service, HTTP forwarding, and bind mount passed\n'
