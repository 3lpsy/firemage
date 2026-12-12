# VMs

A VM belongs to a user and boots a kernel and root disk in Firecracker. Its spec defines the guest resources, files and services.

## Kinds

| Kind | When | Behavior |
| --- | --- | --- |
| job | `kind = "job"`, or omitted with a managed OCI root disk | Every start is a new run on a fresh clone of the base disk; the exit code is recorded. See [Jobs](JOBS.md) |
| persistent | `kind = "persistent"`, or omitted with any other root disk | One live disk that keeps its state across starts; can be paused and snapshotted. See [Persistent VMs](VMS.md) |

The kind is fixed at creation.

## Spec

The spec is a TOML table. Defaults apply when a field is omitted.

| Field | Default | Meaning |
| --- | --- | --- |
| `name` | required | Unique per owner |
| `description` | none | One line of plain text shown beside the name: 1-200 characters, no control or bidirectional formatting characters, no surrounding whitespace |
| `vcpus`, `memory_mib` | 1, 256 | Guest size |
| `memory_management.reclaim` | false | Return unused guest memory to the host; requires kernel balloon and free-page reporting support |
| `kernel` | required to boot | `{ kind = "kernel", name = "..." }` from the catalog, see [Kernels](KERNELS.md) |
| `rootfs` | none | `oci` with `image` and `size_mib` defaulting to 2048, verified `remote` with `url` and `sha256`, or host `local` with `path`. Remote sources require `connection`; see below |
| `initrd`, `drives` | none | Extra assets; `drives` entries have `id` (letters, digits, underscores), `asset` and `read_only` |
| `volumes` | empty | Persistent only: private ext4 disks kept across rebuilds, `{ name, size_mib, guest_path }`. See [Persistent VMs](VMS.md#volumes) |
| `boot_args` | `console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw` | Kernel command line; managed OCI disks add `init=/firemage-init` |
| `workload.command` | image command | Argument array run by the managed init |
| `workload.tty`, `workload.tty_serial` | false, true | Run the main program on a PTY that `vm attach` reaches; needs `web_terminal` and refuses `terminal`. `tty_serial = false` stops copying its output to the serial log. See [Guest agent](GUEST_AGENT.md#main-process-terminal) |
| `environment` | empty | `KEY = "value"` or `KEY = { secret = "name" }` |
| `userdata` | none | Shell script run before the workload, at most 4 MiB. See [Userdata](USERDATA.md) |
| `userdata_asset` | none | Asset ID whose text is the userdata script, instead of `userdata`; portable documents use `userdata_alias`. See [Userdata](USERDATA.md#from-an-asset) |
| `files`, `attachments`, `secret_attachments` | empty | Files the guest receives; at most 256 in total. See [Assets](ASSETS.md) |
| `network` | none | `network`; `address`, `address6` and `mac` are assigned when omitted. See [Networks](NETWORKS.md) |
| `egress_policies` | empty | Ordered policy IDs, updated live. Portable documents use `egress_policy_aliases`. See [Egress](EGRESS.md) |
| `egress_http_port` | 3128 | Guest-facing HTTP proxy port; requires restart |
| `guest_agent` | false | Keep the guest control service available for later live changes; required features also enable the helper. See [Guest agent](GUEST_AGENT.md) |
| `mounts` | empty | Synchronized folder attachments. Portable documents use top-level mount aliases. See [Mounts](MOUNTS.md) |
| `keep_latest` | unset (keep all) | Jobs: finished runs to keep, 1-1000. See [Jobs](JOBS.md#retention) |
| `services` | empty | Opt-in inbound routes by `service_map_id` and `route_id`; requires a managed network. Portable documents use map and route names. See [Services](SERVICES.md) |
| `monitoring` | off | `metadata` or `pcap`. See [Monitoring](MONITORING.md) |
| `metadata` | none | Table served through MMDS; requires a network |
| `terminal`, `web_terminal` | off | Serial console input and the web shell. `web_terminal` takes `command`, `user` (root), `sessions` (each with optional `command`, `user` and `cwd`), `max_sessions` (8), `scrollback_kib` (256) and `detached_timeout_secs` (0, never). See [Guest agent](GUEST_AGENT.md) |
| `security` | jailed | Isolation mode and resource limits. See [Jailer](JAILER.md) |

`security` also sets Firecracker process limits: `memory_overhead_mib` defaults to 256, `pids_max` to 128 and `open_files` to 256. `cpu_percent` and `file_size_mib` are optional.

OCI pulls and remote disk downloads run on the host. Each source selects its own `connection`, separate from the guest's egress policies. Use `connection = { route = { mode = "direct" } }` or select an owned proxy and DNS mode. See [Egress](EGRESS.md) for connection routing and [Manifests](MANIFESTS.md) for portable examples.

Raw specs and the server API accept local disk paths under configured `local_asset_roots`. Server portable imports and exports reject them; direct-mode imports and manifests allow them. See [Assets](ASSETS.md#local-disks).

Attached SOCKS allow rules enable the VM's SOCKS5 listener and select TCP or UDP support. No separate enable flag is needed. Policy changes apply live, while injected guest proxy variables update at the next boot. See [Egress](EGRESS.md).

## Memory management

Set `memory_management.reclaim = true` to let a managed VM return unused pages to
the host. Stop the VM before changing this setting. Its configured RAM and host
memory limit stay the same; Firemage does not inflate a balloon or impose a
smaller working-memory target.

The guest kernel needs `CONFIG_VIRTIO_BALLOON=y` and `CONFIG_PAGE_REPORTING=y`.
The Firemage hardware kernel includes both. Custom kernels must provide these
drivers themselves; enabling the setting alone does not verify reclamation.
The Firemage userspace guest agent is not required. This uses Firecracker's
[free-page reporting](https://github.com/firecracker-microvm/firecracker/blob/v1.17.0/docs/ballooning.md#virtio-balloon-free-page-reporting),
with periodic statistics polling and experimental free-page hinting disabled.

## Files the guest receives

Inline `files`, asset `attachments` and `secret_attachments` are copied onto a read-only seed disk during preparation and installed by the guest init at their destinations with the given `uid`, `gid` and `mode` (0644 for files and attachments, 0600 for secrets). Secret values and `{ secret = ... }` environment entries are resolved from the owner's vault at start and never appear in exports.

Git attachments install a checkout into a destination directory. Each asset
attachment selects cached or refresh-on-start content, every-start or once-only
installation, and replacement or overlay for directories. See [Assets](ASSETS.md).

## Portable documents

`vm import --file` and `vm export` use a portable document with aliases instead of catalog IDs and the spec under `[vm]`. `vm create --file` and `vm update ID FILE` read a raw spec without that wrapper. Creation flags resolve aliases for you.

```toml
version = 1
kernel_alias = "linux"
egress_policy_aliases = ["registry-only"]

[[attachments]]
alias = "source"
destination = "/opt/source.tar.gz"

[vm]
name = "build"
kind = "job"
vcpus = 4
memory_mib = 4096
rootfs = { kind = "oci", image = "docker.io/library/rust:1", size_mib = 8192, connection = { route = { mode = "direct" } } }
workload = { command = ["/bin/sh", "-c", "cd /opt && tar xzf source.tar.gz && cargo build --offline --release"] }
environment = { CARGO_NET_OFFLINE = "true" }
network = { network = "builders" }
monitoring = { level = "metadata" }
```

The same VM from flags, then started with its output captured:

```sh
firemage vm create --name build --image docker.io/library/rust:1 --size-mib 8192 \
  --kernel linux --attach source:/opt/source.tar.gz --vcpus 4 --memory 4096 \
  --network builders --egress-policy registry-only --monitor metadata \
  --command '["/bin/sh","-c","cd /opt && tar xzf source.tar.gz && cargo build --offline --release"]'
firemage vm start build --wait --exit-code
```

`--replace` on `vm create` with flags or `vm import` replaces the definition under the same name and keeps the ID, address and run history.

## Live updates

`vm update ID SPEC.toml` can change supported settings while running: name, description, a Job's `keep_latest`, monitoring, ordered egress policies, SOCKS listener settings, service routes, synchronized mounts, jailed CPU quota and shell access. Mounts and shell access require a compatible guest helper; mount changes pause the workload while files synchronize.

Managed OCI guests receive the required helper on their seed disk. Custom images must install `/usr/local/bin/firemage-guest` and implement its [startup contract](GUEST_AGENT.md#bring-your-own-init). Volumes and IPv6 need it at boot but do not, by themselves, keep a control service running.

Adding the first mount or web terminal requires a restart if the VM did not boot with a resident guest agent. Set `guest_agent = true` before boot to enable those services later without restarting. Removing the last service can apply live; the control process remains available until the next boot.

Environment, the guest-facing HTTP proxy port, boot inputs, memory settings, vCPU count, NIC identity, disk attachments, volumes and shell session limits require stopping the VM. Shell commands, users and configured sessions can change live. A request mixing live and restart-only changes is rejected without saving either. The VM editor and detail tabs show current update support. Incomplete updates stay visible and can be retried with Refresh.

`manifest apply` follows the same rules for each VM and each catalog section. Saved means stored now and used at the next start; live means applied to the running guest or host now; pending means nothing of that VM was saved and the apply reports it with the reason. Ready is a prepared VM that has not started. While a VM is starting, stopping or shutting down, any change to it is pending. An unchanged VM reports `unchanged` and is not rewritten, except while a Stop or an earlier live update is still in progress.

| Section | Change | Stopped | Running | Paused | Ready | Rule |
| --- | --- | --- | --- | --- | --- | --- |
| `vms` | `description`, `keep_latest` (Job), `mounts.startup` | saved | live | live | live | Stored only |
| `vms` | `web_terminal.command`, `.user`, `.sessions` | saved | live | live | live | Read per connection |
| `vms` | `monitoring`, `egress_policies`, `egress`, `socks_listener`, `services` | saved | live | live | live | Needs a host-managed network interface; adding HTTP egress to a guest booted without the proxy bootstrap is pending |
| `vms` | `mounts` | saved | live | pending | pending | Needs a resident guest agent with freezer support; a read-only guest mount change is pending |
| `vms` | `web_terminal` on or off | saved | live | pending | pending | Needs guest terminal support |
| `vms` | `security.cpu_percent` | saved | live | live | live | Jailed VMs with a verified cgroup; otherwise pending |
| `vms` | `web_terminal.max_sessions`, `.scrollback_kib`, `.detached_timeout_secs`; `security.memory_overhead_mib`, `.pids_max`, `.file_size_mib`, `.open_files` | saved | pending | pending | pending | Set when sessions or the VMM start |
| `vms` | `environment`, `egress_http_port`, `userdata`, `userdata_asset`, `userdata_asset_refresh`, `files`, `attachments`, `secret_attachments`, `metadata`, `workload`, `kernel`, `initrd`, `boot_args`, `vcpus`, `memory_mib`, `memory_management`, `terminal`, `guest_agent`, `mount_init`, `kind`, `network` | saved | pending | pending | pending | Boot inputs and NIC identity |
| `vms` | `rootfs`, `drives`, `volumes` | saved within the edit rules | pending | pending | pending | An OCI disk may only grow; existing drives and volumes holding data stay |
| `vms` | `security.mode`, `socket` | refused | refused | refused | refused | Define a new VM |
| `kernels`, `assets` | alias, bytes or source | applied | applied | applied | applied | A guest keeps the seed it booted with until the attachment refreshes |
| `networks` | access `policy` | applied | live | live | live | VMs need a verified managed interface |
| `networks` | topology | refused while any VM references it | refused | refused | refused | |
| `upstream_proxies`, `egress` | definition | applied | live | live | live | Same HTTP bootstrap rule |
| `credential_providers`, `secrets` | source or value | applied | next use | next use | next use | Guest environment and files at the next start |
| `mounts` | `ignore`, `include` | live | live | refused | refused | |
| `mounts` | other fields | applied | refused | refused | refused | Stop the VMs using the mount |
| `service_maps` | definition | applied | live | live | live | A route bound to a VM outside the manifest cannot move |
| `server_trust` | connection | applied | applied, workers restart | same | same | Host, port, mode and key material must match |
| `identity_bindings` | grants | applied | live | live | live | Changed workers drain and refresh |
| `start` | named VMs | started | fails | fails | started | A pending VM is never started |

A pending VM keeps every service route it holds, so a manifest that also removes or moves one of those routes fails its section until the VM stops.

## Lifecycle

| Verb | Effect |
| --- | --- |
| `vm prepare` | Pull the image, build the root disk and seed without booting |
| `vm start` | Boot; a Job takes per-run overrides |
| `vm pause`, `vm resume` | Freeze and thaw the guest |
| `vm shutdown` | Request guest shutdown; show pending shutdown until the guest exits |
| `vm stop` | Kill the Firecracker process |
| `vm refresh` | Reconcile the recorded state with the Firecracker process; a VM whose VMM is gone becomes `stopped`, or `failed` when it was still `starting` |
| `vm launch` | Boot a trusted VM without Firemage's disk and seed preparation |
| `vm wait --timeout 900 [--exit-code]` | Block until the VM stops; `vm start --wait` does both in one step |
| `vm rebuild [--image REF] [--size-mib N]` | Replace a stopped Persistent root disk or refresh a Job base; volumes and finished runs stay. See [Persistent VMs](VMS.md#rebuild) and [Jobs](JOBS.md#refresh-the-base-image) |
| `vm volume delete VM NAME` | Delete a stopped VM's volume disk; the next start recreates it empty |
| `vm delete [--delete-snapshots]` | Remove the VM, its disks, volumes, runs and logs |

Shutdown asks the managed guest supervisor to stop through the authenticated
guest control channel. Older helpers and custom init systems receive Ctrl-Alt-Del.
The UI shows **Shutting down** while the guest exits. Repeating the request returns
the same operation without resending. If delivery could not be confirmed, the UI
says so. Refresh observes the guest, and Force Stop remains available for an
owned VM that does not exit. Configuration changes and Pause are unavailable
while shutdown is pending.

The managed guest gives workload processes and shell sessions up to 10 seconds to
exit after TERM, proceeding as soon as they exit. It then terminates any remaining
workload processes. Mount services remain available for final synchronization, which can take up to 120 seconds.
The serial log reports workload exit time, final sync time, and pending outbound
mount IDs every five seconds while waiting.
Persistent keep-alive does not prevent an explicit shutdown.

Existing managed guests receive the updated helper on their next start. New
OCI disks also support shutdown without a guest helper. An older prepared OCI
disk without a managed helper needs an explicit root-disk rebuild to receive
the new init. Rebuild replaces that root disk; see [Persistent VMs](VMS.md#rebuild).
Custom guest init systems remain responsible for handling Ctrl-Alt-Del.

## Logs and files

`vm logs ID --stream serial|firecracker [--run RUN] [--follow]` reads guest or VMM logs. Serial logs rotate at `serial_max_bytes`, 32 MiB by default, into numbered segments, of which the newest `serial_max_segments` (8) are kept. `--segment N` reads one segment; `--full` prints them oldest first and then the live log. `--follow` follows the new live file after rotation. Firecracker logs are truncated at each launch.

`vm file ls|cp` reads files from a stopped root disk or finished run. Guest paths are relative to the disk root. `vm launch-plan` prints the resolved Firecracker calls without booting.

## Related

[Jobs](JOBS.md), [Persistent VMs](VMS.md), [Userdata](USERDATA.md), [Assets](ASSETS.md), [Snapshots](SNAPSHOTS.md), [CLI](CLI.md), [Direct mode](DIRECT.md)
