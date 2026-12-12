# Persistent VMs

A persistent VM keeps its root disk across starts and supports pause, resume and snapshots. Managed OCI guests stay up after the main program exits; custom images control their own shutdown.

## Boot sequence

Each start boots the same disk. The managed init mounts the seed, applies networking and environment, installs files, runs userdata again, then runs the workload command; the guest keeps running when that command returns. Files that must be installed once belong in the disk, not in the seed; see [Userdata](USERDATA.md).

## Lifecycle

Use the [VM lifecycle commands](VM.md#lifecycle) to start, pause, resume, shut down or stop a guest. A failed pause or resume leaves the VM in its observed state and reports the error. Supported [live updates](VM.md#live-updates) do not require stopping it.

Per-run overrides are a Job feature. Persistent VMs boot their saved definition and keep one serial log history across boots.

## Console and logs

`terminal = true` in the spec attaches the serial console so an administrator can type into `ttyS0` from the web UI; each write is 1 to 4096 bytes. `vm logs ID --stream serial|firecracker [--follow]` reads the same console and the VMM log from the CLI; the serial log spans boots and rotates into numbered segments at `serial_max_bytes` (`--segment N`, `--full`, see [VM](VM.md)). A server restart drops the console; stop and start the VM to reattach it.

With `web_terminal`, `vm shell ID NAME` starts a named shell session that keeps running after the client disconnects, the server restarts or the VM is paused. Reattach with the same command; `vm session list|kill ID` manages them. `web_terminal.sessions` fixes what a name runs and `web_terminal.user` the default account; `vm session add|delete` keeps extra named sessions on the VM outside its definition. See [Guest agent](GUEST_AGENT.md#named-sessions).

For an interactive agent as the main program, set `workload.tty` and attach to it with `vm attach ID`; detaching (`ctrl-p,ctrl-q`) leaves it running, and the VM keeps running when it exits:

```toml
kind = "persistent"
rootfs = { kind = "oci", image = "registry.example/agent:latest", connection = { route = { mode = "direct" } } }
web_terminal = {}
workload = { command = ["/usr/local/bin/agent"], tty = true, tty_serial = false }
```

See [Guest agent](GUEST_AGENT.md#main-process-terminal).

## Volumes

`volumes` gives a Persistent VM private ext4 disks that outlive its root disk:

```toml
volumes = [{ name = "cache", size_mib = 131072, guest_path = "/cache" }]
```

- `name` matches `[a-z][a-z0-9_]{0,15}`, labels the filesystem and names the disk `volume-<name>.ext4` in the VM directory. `rootfs` and `firemage*` are reserved, and a drive cannot use the id `volume_<name>`.
- `size_mib` is 64 to 2097152 (2 TiB). A volume with a disk can grow: raise `size_mib` and restart, and the host extends the disk and the guest grows the mounted filesystem. It never shrinks. The disk is sparse: space is allocated as the guest writes and is not returned when it deletes files. Firemage checks no free space up front.
- `guest_path` is a normalized absolute path outside `/firemage`, `/proc`, `/sys`, `/dev` and `/run`, not nested in another volume and not at or under a synchronized mount. At most eight volumes.
- Volumes require the guest helper, automatically provided to managed OCI guests. Custom images must install it and follow the [startup contract](GUEST_AGENT.md#bring-your-own-init). The first start creates each volume empty. `setup.sh` mounts them `nodev,nosuid` before installing files; a missing or ambiguous label stops boot. An init that skips setup must mount them itself, for example `mount LABEL=cache /cache`. Other drives must not reuse the label.
- A volume with a disk keeps its size, and removing it from the spec is refused. `vm volume delete ID NAME` deletes the disk of a stopped VM; while the definition stays, the next start creates it empty, so this is also the reset. New volumes and new guest paths apply on the next start.
- `vm volume list ID` and the Storage tab show each volume's capacity and host allocation, including filesystem metadata. Before the first start, no disk exists.
- `vm delete` removes volumes, `vm duplicate` and a new `vm import` start with empty ones, `vm import --replace` keeps them and `vm export` carries only the definitions.
- Raw `vm snapshot export|import` keeps volumes in place, so a restore needs the same definitions and disks. Library snapshots refuse VMs with volumes.
- The automatic jail file size limit covers the largest volume; a smaller `security.file_size_mib` is refused.

## Rebuild

`vm rebuild ID` replaces a stopped persistent VM's root disk with a fresh copy of its image. All changes written to that root disk are lost. Volumes, extra drives, hardware grants, addresses, snapshots and logs remain.

`--image REF` and `--size-mib N` change the OCI image or capacity while preserving registry access and connection settings. Rebuild resolves the image tag again and reuses cached layers. The host needs space for both disks during preparation, plus uncached image data. A failed pull leaves the old disk in place. See `oci_cache_max_bytes` in [Configuration](CONFIG.md).

In the web UI, open Storage → Root Disk → Rebuild root disk. Keep the current
reference to repull its tag, or enter another tag or digest. Confirm the loss of
root disk data; Start this VM after rebuilding is optional and off by default.
View progress reopens an accepted operation after closing its dialog. An interrupted
server operation is reported for review and never replays an automatic start.

## Grow the root disk

To grow an existing managed OCI root disk without losing its data, stop the VM, increase only `rootfs.size_mib` with Storage → Root Disk → Increase size, `vm update`, the API, or a manifest, then start it. Sizes up to 65536 MiB are supported. The next cold start checks and grows the sparse image and its ext4 filesystem in place before launching the VM. Changing only `rootfs.registry.auth` updates credentials for the next pull on a running or stopped VM and preserves its disk. Shrinking, replacing the image, or changing the registry realm, CA or connection requires an explicit rebuild.

A failed check or resize prevents boot; the pending resize is retried on the next start. The host needs free space for filesystem metadata and future guest writes. Memory-only snapshots from before a resize can no longer restore over that disk; library snapshots retain their matching disk copies.

## Files

File extraction requires a stopped VM: `vm file ls ID [GUEST_PATH]` lists a directory and `vm file cp ID GUEST_PATH OUTPUT` copies one file. Guest paths are relative to the disk root, for example `opt/output.bin`.

## Example: builder VM

This builder keeps its toolchain cache between builds and exposes a web shell. Pause it to save a reusable snapshot.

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
rootfs = { kind = "oci", image = "docker.io/library/rust:1", size_mib = 16384, connection = { route = { mode = "direct" } } }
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
