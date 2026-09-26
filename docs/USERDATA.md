# Userdata

Userdata is a shell script that the guest init runs after networking, environment and file installation and before the workload.

## The seed disk

Everything a VM receives at boot travels on a read-only 64 MiB ext4 disk labeled `firemage-seed`, mounted at `/firemage/input`. It is rebuilt on every start from the current definition, so a replaced asset or edited script takes effect on the next boot. Userdata lives at `/firemage/input/user-data` and is limited to 4 MiB.

| Seed path | Content |
| --- | --- |
| `user-data` | The userdata script |
| `firemage/network.sh` | Interface, address and route setup |
| `firemage/environment.sh` | Exported environment, secrets already resolved |
| `firemage/setup.sh` | Installs `files`, attachments and secret attachments at their destinations |
| other files | Inline `files` and attachments before installation |

## Order of operations

The managed init of an OCI root disk runs, in order: mount the seed, `network.sh`, `environment.sh`, `setup.sh`, `/bin/sh user-data`, then the workload command. A failing userdata script skips the workload and the run records that failure. Userdata is not cloud-init; it is a plain script.

Environment changes made inside the script stay in that shell. Values the workload needs go in the VM `environment` table or in `--env` on a Job start; see [VMs](VM.md).

## Example

The build Job checks its input, unpacks the vendored source tree and leaves a note in the output directory before the workload builds.

```toml
userdata = """#!/bin/sh
set -eu
test -f /opt/source.tar.gz
mkdir -p /opt/src && tar -C /opt/src -xzf /opt/source.tar.gz
printf '%s\n' "$BUILD_PROFILE" > /firemage/output/profile.txt
"""

[environment]
BUILD_PROFILE = "release"
REGISTRY_TOKEN = { secret = "registry-token" }

[[files]]
path = "cargo-config.toml"
content = "[net]\noffline = true\n"
destination = "/root/.cargo/config.toml"
uid = 0
gid = 0
mode = 0o600
```

A Job can swap the script for one run with `vm start ID --userdata FILE`; a Persistent VM runs its script again on every start, so keep it idempotent.

## Bring your own init

A root disk without the managed init can follow the same protocol. When the kernel command line carries `firemage.seed=1`, mount `/dev/vdb` read only, run `firemage/network.sh`, source `firemage/environment.sh`, run `firemage/setup.sh`, then run `user-data`. For a Job, write the workload exit status to `/firemage/output/exit-code` before halting so `vm wait --exit-code` can report it; see [Jobs](JOBS.md).

## Related

[VMs](VM.md), [Jobs](JOBS.md), [Assets](ASSETS.md), [Guest agent](GUEST_AGENT.md)
