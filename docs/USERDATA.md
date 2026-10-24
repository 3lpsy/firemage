# Userdata

Userdata is a shell script that the guest init runs after networking, environment and file installation and before the workload.

## The seed disk

Boot files travel on a read-only ext4 disk labeled `firemage-seed`, mounted at `/firemage/input`. Its capacity grows with its contents, with a 64 MiB minimum. Firemage rebuilds it at each start from the current definition. Userdata lives at `/firemage/input/user-data` and is limited to 4 MiB.

| Seed path | Content |
| --- | --- |
| `user-data` | The userdata script |
| `firemage/network.sh` | Interface, address and route setup |
| `firemage/environment.sh` | Exported environment, secrets already resolved, and [hardware](HARDWARE.md#service-clients) client variables for granted methods |
| `firemage/setup.sh` | Installs `files`, attachments and secret attachments at their destinations |
| `firemage/volumes.json` | [Volume](VMS.md#volumes) names and guest paths; `setup.sh` mounts them first |
| `firemage/ca.pem` | Public egress CA on `firemage-only` networks |
| `firemage/trust-ca.sh` | Managed OCI on `firemage-only` networks: adds `ca.pem` to the system trust store; `setup.sh` runs it |
| other files | Inline `files` and attachments before installation |

## Order of operations

The managed init of an OCI root disk runs, in order: mount the seed, `network.sh`, `environment.sh`, `setup.sh`, `/bin/sh user-data`, then the workload command. A failing userdata script skips the workload and the run records that failure. Userdata is not cloud-init; it is a plain script.

Mount roots and their configured ownership are ready before userdata. Mount
contents sync in the background unless the attachment has
`startup = "blocking"`. Choose blocking startup when the script depends on
those initial contents. Otherwise it can inspect or wait for a selected mount
using `/firemage/input/firemage/firemage-guest mounts status --json` or
`/firemage/input/firemage/firemage-guest mounts wait /workspace --timeout 120`.
Custom images use their installed `/usr/local/bin/firemage-guest` instead. See [Guest agent](GUEST_AGENT.md#bring-your-own-init) for the startup contract.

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

## From an asset

A script kept in the asset catalog can serve as userdata for many VMs. A raw spec names it with `userdata_asset = "<asset id>"`; portable documents and manifests use `userdata_alias` beside `kernel_alias`:

```toml
[[assets]]
alias = "agent-init"
filename = "agent-init.sh"
file = "common/agent-init.sh"

[[vms]]
[vms.config]
version = 1
kernel_alias = "linux"
userdata_alias = "agent-init"

[vms.config.vm]
name = "agent-a"
```

Inline `userdata` and `userdata_asset` are mutually exclusive. The asset must be UTF-8 text without NUL bytes, at most 4 MiB. Firemage copies it byte for byte, without `${VAR}` interpolation. Manifest `userdata_file` is a separate, interpolated per-run override for Jobs.

Replacing the asset changes the script used on the next start. An invalid replacement is refused, and a referenced asset cannot be deleted. A Job's `--userdata FILE` overrides it for that run. Use `vm create --userdata-asset ALIAS` or choose Asset in the VM editor. The VM's Boot tab lets you edit inline userdata or open its referenced asset.

For a remote URL script, set `userdata_asset_refresh = "on_start"` in the VM
spec to require a fresh download at each preparation/start. The default is
`"cached"`. A download failure blocks that operation. Git directory assets cannot
serve as userdata. An inline Job override clears the asset refresh policy for
that run.

## Bring your own init

Custom images must implement the seed startup protocol. When the kernel command line contains `firemage.seed=1`, mount the seed read-only, run `firemage/network.sh`, source `firemage/environment.sh`, run `firemage/setup.sh`, then run `user-data`. Use the [guest startup contract](GUEST_AGENT.md#bring-your-own-init) when mounts or other helper features are enabled.

For a Job, write the workload exit status to `/firemage/output/exit-code` before halting. Custom images do not receive `trust-ca.sh`; install `firemage/ca.pem` in their trust store when clients need the egress CA. `setup.sh` mounts volumes; an init that skips it must mount them itself, for example `mount LABEL=cache /cache`.

## Related

[VMs](VM.md), [Jobs](JOBS.md), [Assets](ASSETS.md), [Guest agent](GUEST_AGENT.md)
