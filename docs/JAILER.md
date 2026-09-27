# Jailer

Every VM runs in one of three isolation modes, fixed at creation, that decide who starts the Firecracker process and what confines it.

## Modes

| Mode | Host behavior | Required setting |
| --- | --- | --- |
| `jailed` (default) | Firecracker under the jailer: private filesystem, a distinct non-root identity, seccomp, cgroup v2 and resource limits | A reserved UID/GID range and the host prerequisites below |
| `trusted` | Firecracker started directly under the daemon's own identity | `allow_trusted_vms = true` |
| `external` | A Firecracker process and socket provisioned by the caller | `allow_external_vms = true` and `external_socket_roots` |

Network policy, egress rules, secrets, seed files and userdata work the same in every mode. Trusted mode does not admit arbitrary local asset paths or external sockets, and an external supervisor owns the isolation and limits of its own process.

## Host prerequisites for jailed VMs

Run the server as root, or with the privileges for KVM, TAP devices, nftables, jailer mounts and cgroup v2. Install matching Firecracker and jailer releases on root-owned paths, plus bubblewrap for guest file extraction in every VM mode (`extraction_isolation = "none"` reads with the host `debugfs` instead). The data directory and all of its ancestors must be root-owned and not group/world writable; `/var/lib/firemage` qualifies, a home or checkout directory does not. Reserve a UID/GID range that overlaps neither host accounts nor container subordinate ids; Firemage never guesses one, and an identity stays reserved while its VM exists.

```toml
[server]
data_dir = "/var/lib/firemage"
local_asset_roots = ["/var/lib/firemage/assets"]
jailer = "/usr/local/bin/jailer"
firecracker = "/usr/local/bin/firecracker"
jailer_cgroup_parent = "firemage"
# Reserve and validate this range on the deployment host.
jailer_uid_base = 1000000
jailer_uid_count = 1024
```

| Setting | Meaning |
| --- | --- |
| `jailer`, `firecracker` | Executables; jailed launch checks their ownership |
| `jailer_uid_base`, `jailer_uid_count` | The reserved identity range, set together; each jailed VM takes one id |
| `jailer_cgroup_parent` | cgroup v2 parent for the VMM cgroups |
| `local_asset_roots` | Directories a `local` root disk may come from; empty by default |
| `external_socket_roots` | Directories an external VM's socket may live in |
| `firecracker_args` | Extra VMM arguments; requires trusted mode |
| `allow_unrestricted_raw_api` | Permit host-resource mutations through `vm api` |

Without a range only trusted VMs can run, and only when allowed. [Direct mode](DIRECT.md) applies the same rules as the deploying user, and its `dispose` removes TAPs, nftables tables, cgroups and orphan VMMs. The full setting list is in [Server configuration](CONFIG.md).

## Resource limits

The `security` table of a VM spec carries the caps applied to the jailed process.

```toml
[security]
mode = "jailed"
memory_overhead_mib = 256   # cgroup ceiling is guest RAM plus this; swap is off
pids_max = 128              # includes VMM threads
open_files = 256
# cpu_percent = 100         # per vCPU
# file_size_mib = 4096      # computed at launch when omitted
```

The automatic file size limit covers the writable disks and guest memory plus snapshot overhead; an explicit value must fit them too. These are per-file limits, not a storage quota. Put the data directory on a filesystem with its own quota.

## Raw Firecracker access

`vm api ID METHOD PATH [--file BODY.toml]` forwards any Firecracker call. By default only read-only inspection and the safe lifecycle, metadata and balloon operations pass. Mutating host resources needs an enabled trusted or external mode plus `allow_unrestricted_raw_api = true`; jailed VMs never allow it, and firemage-only network restrictions stay enforced.

## Related

[VMs](VM.md), [Server configuration](CONFIG.md), [Guest agent](GUEST_AGENT.md), [Direct mode](DIRECT.md), [Snapshots](SNAPSHOTS.md)
