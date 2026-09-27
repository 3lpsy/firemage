# Snapshots

A snapshot captures a paused Persistent VM, memory and disks included, into a library entry that restores in seconds on a compatible host.

## Requirements

| Operation | Requirement |
| --- | --- |
| `vm snapshot save` | The VM is paused, Persistent and jailed; the archive fits `snapshot_max_bytes` (64 GiB by default) |
| `vm snapshot restore` | The target VM is stopped, Persistent and jailed; it comes back paused |
| Restore compatibility | Same Firecracker version and architecture; same vCPUs, memory, initrd, drives, web terminal capability, guest proxy port, network interface, IP and MAC as the target |

Job VMs cannot be snapshotted; every run starts from the base disk instead. The Firecracker state file itself is limited to 64 MiB.

## Per-VM verbs

| Verb | Effect |
| --- | --- |
| `vm snapshot save ID ALIAS` | Save the paused VM into the library under an alias |
| `vm snapshot restore ID SNAPSHOT` | Load a library snapshot, by alias or id, into the stopped VM |
| `vm snapshot export ID --snapshot-path FILE --memory-path FILE` | Write raw Firecracker state and memory files |
| `vm snapshot import ID --snapshot-path FILE --memory-path FILE` | Load raw files into a fresh VMM |

Raw paths are bare filenames inside the VM's private directory, `data_dir/vms/<id>/snapshots/`; a jailed restore accepts only that VM's own recorded files.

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

A `.fmsnap` file is a gzip tar with a versioned manifest, the Firecracker state and memory files, private copies of the kernel and disk files, and SHA-256 hashes of every member. The manifest carries the saved network definition; a restore requires the target VM's network to have the same subnet, gateway and policy, and the VM the same address and MAC.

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
