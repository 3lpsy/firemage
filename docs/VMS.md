# Persistent VMs

A Persistent VM keeps one live disk across starts, stays up after its main program exits and can be paused, snapshotted and restored.

## Boot sequence

Each start boots the same disk. The managed init mounts the seed, applies networking and environment, installs files, runs userdata again, then runs the workload command; the guest keeps running when that command returns. Files that must be installed once belong in the disk, not in the seed; see [Userdata](USERDATA.md).

## Lifecycle

| Verb | Effect |
| --- | --- |
| `vm prepare ID` | Build the disk and seed without booting |
| `vm start ID` | Boot the live disk |
| `vm pause ID`, `vm resume ID` | Freeze and thaw the guest; a paused VM can be snapshotted |
| `vm shutdown ID` | Ctrl-Alt-Del; the guest init must handle it |
| `vm stop ID` | Kill the Firecracker process |
| `vm launch ID` | Boot a trusted VM without disk and seed preparation; not on firemage-only networks |
| `vm update ID --file SPEC.toml` | Replace the definition while stopped |

Per-run overrides are a Job feature; a Persistent VM boots exactly its definition. A stopped VM keeps one history of serial and Firecracker logs.

## Console and logs

`terminal = true` in the spec attaches the serial console so an administrator can type into `ttyS0` from the web UI; each write is 1 to 4096 bytes. `vm logs ID --stream serial|firecracker [--follow]` reads the same console and the VMM log from the CLI. A server restart drops the console; stop and start the VM to reattach it.

## Files

The disk is read only while the VM is stopped: `vm file ls ID [GUEST_PATH]` lists a directory and `vm file cp ID GUEST_PATH OUTPUT` copies one file. Stop the VM before extracting build results.

## Example: builder VM

A builder that keeps its toolchain cache warm between builds. The web shell lets an administrator inspect it, and a snapshot of the warmed state restores in seconds.

```toml
version = 1
kernel_alias = "linux"

[vm]
name = "builder"
kind = "persistent"
vcpus = 4
memory_mib = 4096
terminal = true
web_terminal = { command = ["/bin/bash", "-i"] }
rootfs = { kind = "oci", image = "docker.io/library/rust:1", size_mib = 16384 }
network = { network = "builders", address = "10.77.2.3", mac = "02:fc:00:00:02:03" }
userdata = """#!/bin/sh
mkdir -p /var/cache/cargo
"""
```

```sh
firemage vm import --file builder.toml
firemage vm start builder
firemage vm pause builder
firemage vm snapshot save builder warm-cache
firemage vm resume builder
```

## Related

[VMs](VM.md), [Jobs](JOBS.md), [Snapshots](SNAPSHOTS.md), [Guest agent](GUEST_AGENT.md), [Userdata](USERDATA.md)
