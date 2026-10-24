#!/usr/bin/env bash
# Build the pinned hardware guest kernel without guest-side module dependencies.
set -euo pipefail
project_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
exec python3 "$project_dir/ci/kernel/build.py" "${1:-$project_dir/dist/hardware-kernel}"
