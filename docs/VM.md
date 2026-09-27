# VMs

A VM is a definition, owned by a user, that Firemage boots as a Firecracker microVM from a kernel, a root disk and the files and settings in its spec.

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
| `vcpus`, `memory_mib` | 1, 256 | Guest size |
| `kernel` | required to boot | `{ kind = "kernel", name = "..." }` from the catalog, see [Kernels](KERNELS.md) |
| `rootfs` | none | `oci` (`image`, `size_mib` 2048, registry auth), `remote` (`url`, `sha256`), or `local` (`path`, direct mode only) |
| `initrd`, `drives` | none | Extra assets; `drives` entries have `id`, `asset` and `read_only` |
| `boot_args` | `console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw` | Kernel command line; managed OCI disks add `init=/firemage-init` |
| `workload.command` | image command | Argument array run by the managed init |
| `environment` | empty | `KEY = "value"` or `KEY = { secret = "name" }` |
| `userdata` | none | Shell script run before the workload, at most 4 MiB. See [Userdata](USERDATA.md) |
| `files`, `attachments`, `secret_attachments` | empty | Files the guest receives; at most 256 in total. See [Assets](ASSETS.md) |
| `network` | none | `network`, `address`, `mac`. See [Networks](NETWORKS.md) |
| `egress_policy`, `egress_http_port` | none, 3128 | Guest-facing proxy. See [Egress](EGRESS.md) |
| `monitoring` | off | `metadata` or `pcap`. See [Monitoring](MONITORING.md) |
| `metadata` | none | Table served through MMDS; requires a network |
| `terminal`, `web_terminal` | off | Serial console input and the web shell. See [Guest agent](GUEST_AGENT.md) |
| `security` | jailed | Isolation mode and resource limits. See [Jailer](JAILER.md) |

`security` also carries the limits enforced on the Firecracker process: `memory_overhead_mib` (256), `pids_max` (128), `open_files` (256), optional `cpu_percent` and `file_size_mib`.

## Files the guest receives

Inline `files`, asset `attachments` and `secret_attachments` are copied onto a read-only seed disk during preparation and installed by the guest init at their destinations with the given `uid`, `gid` and `mode` (0644 for files and attachments, 0600 for secrets). Secret values and `{ secret = ... }` environment entries are resolved from the owner's vault at start and never appear in exports.

## Portable documents

`vm create --file`, `vm import` and `vm export` use a portable document: aliases instead of catalog ids, the spec under `[vm]`.

```toml
version = 1
kernel_alias = "linux"
egress_policy_alias = "registry-only"

[[attachments]]
alias = "source"
destination = "/opt/source.tar.gz"

[vm]
name = "build"
kind = "job"
vcpus = 4
memory_mib = 4096
rootfs = { kind = "oci", image = "docker.io/library/rust:1", size_mib = 8192 }
workload = { command = ["/bin/sh", "-c", "cd /opt && tar xzf source.tar.gz && cargo build --offline --release"] }
environment = { CARGO_NET_OFFLINE = "true" }
network = { network = "builders", address = "10.77.2.2", mac = "02:fc:00:00:02:02" }
monitoring = { level = "metadata" }
```

The same VM from flags, then started with its output captured:

```sh
firemage vm create --name build --image docker.io/library/rust:1 --size-mib 8192 \
  --kernel linux --attach source:/opt/source.tar.gz --vcpus 4 --memory 4096 \
  --network builders --address 10.77.2.2 --mac 02:fc:00:00:02:02 \
  --egress-policy registry-only --monitor metadata \
  --command '["/bin/sh","-c","cd /opt && tar xzf source.tar.gz && cargo build --offline --release"]'
firemage vm start build --wait --exit-code
```

`--replace` on `vm create` or `vm import` swaps the definition under the same name and keeps the id, address and run history. Definitions change only while the VM is stopped: `vm update ID SPEC.toml`, `vm attachment add|remove`, `vm duplicate ID NAME`.

## Lifecycle

| Verb | Effect |
| --- | --- |
| `vm prepare` | Pull the image, build the root disk and seed without booting |
| `vm start` | Boot; a Job takes per-run overrides |
| `vm pause`, `vm resume` | Freeze and thaw the guest |
| `vm shutdown` | Send Ctrl-Alt-Del; the guest must handle it |
| `vm stop` | Kill the Firecracker process |
| `vm refresh` | Reconcile the recorded state with the Firecracker process; a VM whose VMM is gone becomes `stopped`, or `failed` when it was still `starting` |
| `vm launch` | Boot a trusted VM without Firemage's disk and seed preparation |
| `vm wait --timeout 900 [--exit-code]` | Block until the VM stops; `vm start --wait` does both in one step |
| `vm delete [--delete-snapshots]` | Remove the VM, its disks, runs and logs |

`vm logs ID --stream serial|firecracker [--run RUN] [--follow]` reads the console and VMM logs. `vm file ls|cp` reads files from a stopped disk or a finished run, and `vm launch-plan` prints the resolved Firecracker calls without booting.

## Related

[Jobs](JOBS.md), [Persistent VMs](VMS.md), [Userdata](USERDATA.md), [Assets](ASSETS.md), [Snapshots](SNAPSHOTS.md), [CLI](CLI.md), [Direct mode](DIRECT.md)
