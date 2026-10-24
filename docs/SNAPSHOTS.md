# Snapshots

A library snapshot saves a paused persistent VM, including memory and copies of its disks. Restore requires a compatible host and returns the VM paused.

## Requirements

| Operation | Requirement |
| --- | --- |
| `vm snapshot save` | The VM is paused, Persistent, jailed and has no volumes; the archive fits `snapshot_max_bytes` (64 GiB by default) |
| `vm snapshot restore` | The target VM is stopped, Persistent, jailed and has no volumes; it comes back paused |
| Restore compatibility | Same Firecracker major/minor release and architecture; compatible devices, memory settings, terminal limits, mount bindings and guest networking, as described below |

Compatibility checks require the same vCPUs, memory, memory-management settings, initrd presence, drive IDs and read-only flags, network interface, IP addresses and MAC. An existing HTTP proxy endpoint must keep its guest-facing port. Raw imports also require the original compatible disk files.

Shell sessions and the main process live in guest memory. They survive restore detached; reattach with `vm shell ID NAME` or `vm attach ID`. Web terminal capability and session limits must match, as must `workload.tty` and `workload.tty_serial`. Shell command, user and configured session definitions may differ.

Mount data bindings must match. Mounted snapshots require a helper that supports freezing the workload and reconciling files before resuming it. See [Mounts](MOUNTS.md) for synchronization and conflict behavior after restore.

Firecracker patch upgrades within the same major/minor release are accepted, for example 1.17.0 to 1.17.1. A 1.16 snapshot cannot restore on 1.17. An incompatible restore reports the saved and current releases.

Job VMs cannot be snapshotted; every run starts from the base disk instead. The Firecracker state file itself is limited to 64 MiB.

## Per-VM verbs

| Verb | Effect |
| --- | --- |
| `vm snapshot save ID ALIAS` | Save the paused VM into the library under an alias |
| `vm snapshot restore ID SNAPSHOT` | Load a library snapshot, by alias or id, into the stopped VM |
| `vm snapshot export ID --snapshot-path FILE --memory-path FILE` | Write raw Firecracker state and memory files |
| `vm snapshot import ID --snapshot-path FILE --memory-path FILE` | Load raw files into a fresh VMM |

Raw paths are bare filenames inside the VM's private directory, `data_dir/vms/<id>/snapshots/`; a jailed restore accepts only that VM's own recorded files. Raw snapshots leave [volumes](VMS.md#volumes) in place and record their definitions, so a restore needs the same volumes and their disks. Growing a root disk invalidates raw snapshots made before the resize; library snapshots retain matching disk copies.

A restore keeps the previous `firecracker.log` and `firecracker-stderr.log` as `<name>.before-restore` in the VM directory; the next restore overwrites them.

## Library verbs

| Verb | Effect |
| --- | --- |
| `snapshot list`, `snapshot get ID` | Browse the library |
| `snapshot download ID FILE` | Write the `.fmsnap` archive to a new local path |
| `snapshot upload FILE --alias ALIAS [--trusted]` | Import an archive |
| `snapshot trust ID` | Administrator approval of an uploaded archive |
| `snapshot delete ID` | Remove an entry |

An uploaded archive cannot be restored until an administrator marks it trusted, either with `--trusted` at upload or `snapshot trust` later. Snapshots saved on the host are trusted already. `vm delete --delete-snapshots` removes a VM's library entries with it.

## Archive format

A `.fmsnap` file is a gzip tar with a versioned manifest, the Firecracker state and memory files, private copies of the kernel and disk files, and SHA-256 hashes of every member. The manifest carries the saved network definition; a restore requires the target VM's network to have the same IPv4/IPv6 subnets, gateways and policy. A network rename is allowed when its definition remains compatible.

## Example: warmed builder

The builder VM from [Persistent VMs](VMS.md) is paused after its first build, saved, and restored later on another host that runs the same Firecracker release.

```sh
firemage vm pause builder
firemage vm snapshot save builder warm-cache
firemage snapshot download warm-cache warm-cache.fmsnap

# On the second host, with a stopped VM of the same shape.
firemage snapshot upload warm-cache.fmsnap --alias warm-cache --trusted
firemage vm snapshot restore builder warm-cache
firemage vm resume builder
```

## Related

[Persistent VMs](VMS.md), [VMs](VM.md), [Jailer](JAILER.md), [Server configuration](CONFIG.md), [Networks](NETWORKS.md)
