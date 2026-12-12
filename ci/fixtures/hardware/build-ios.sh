#!/usr/bin/env bash
# Build the deployed client from a verified archive and the pinned XCTest patch.
set -euo pipefail
output="${1:?usage: build-ios.sh OUTPUT_DIRECTORY}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
inputs="$(cd "$(dirname "$0")" && pwd)"
go_bin="${GO_BIN:-go}"
export GOPROXY="${FIREMAGE_GO_PROXY:-https://proxy.golang.org}"
[[ "$GOPROXY" == https://* && "$GOPROXY" != *'@'* && "$GOPROXY" != *','* && "$GOPROXY" != *'|'* ]] \
    || { echo 'A single credential-free HTTPS Go dependency proxy is required.' >&2; exit 1; }
export GOWORK=off GOTOOLCHAIN=local CGO_ENABLED=0 GOMAXPROCS="${GOMAXPROCS:-2}"
state="$(mktemp -d)"
trap 'chmod -R u+w "$state"; rm -rf -- "$state"' EXIT
archive="$state/client.zip"
curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 30 --max-time 600 \
    "${GOPROXY%/}/github.com/danielpaulus/go-ios/@v/v1.3.2.zip" -o "$archive"
printf '669fd80ac8908792c0c5715680391f0f77149af7afa7ebc8361fd2d54ce50478  %s\n' "$archive" | sha256sum --check --status
printf '748350c289b9eecfa139a2ebfe51083eae529a04030b2a74b425483d66d765f4  %s\n' "$inputs/go-ios-nullable-xctest.patch" | sha256sum --check --status
# Go module zips hold only relative regular files; refuse any absolute or parent path before unpacking.
entries="$(unzip -Z1 "$archive")"
while IFS= read -r entry; do
    [[ "$entry" != /* && "/$entry/" != */../* ]] || { echo "Unsafe go-ios archive entry: $entry" >&2; exit 1; }
done <<< "$entries"
unzip -q "$archive" -d "$state"
cd "$state/github.com/danielpaulus/go-ios@v1.3.2"
git apply "$inputs/go-ios-nullable-xctest.patch"
"$go_bin" test -mod=readonly -p 2 ./ios/nskeyedarchiver
"$go_bin" build -mod=readonly -trimpath -buildvcs=false -p 2 -o "$output/ios" .
"$go_bin" version > "$output/go-version.txt"
sha256sum "$output/ios"
