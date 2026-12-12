# Firemage

Firemage runs [Firecracker](https://firecracker-microvm.github.io/) microVMs from OCI images and disk images as a service. One binary is the server with an HTTP API and a web UI, the CLI, and a serverless direct mode for CI and single hosts.

**Status**: work in progress. The server has not had a third-party security review; do not expose it on adversarial networks.

## Features

- Jobs start from fresh disk clones; persistent VMs retain their disks, support
  root-disk growth, persistent volumes and snapshots.
- Ordered egress policies filter HTTP requests, SOCKS5 TCP/UDP destinations and
  fixed tunnels. Each outbound resource selects its own connection and DNS.
- Host-managed SSH, Git signing and HTTPS credentials keep private keys outside
  guests. Secrets can be stored locally or read from Vault.
- Synchronized mounts connect local directories, remote CLI directories and
  object storage. Service maps publish selected guest ports.
- Optional hardware grants forward raw USB, selected usbmuxd services or
  Bluetooth operations to a VM.
- Credential activity is recorded. Network and hardware recording are
  configurable; optional network packet captures can contain application data.
- Jailed VMs use separate host identities, cgroups and network policy. Direct
  mode uses the same engine without a server.

## Quickstart

Use a Linux host with KVM. Install matching Firecracker and jailer releases,
currently tested with 1.17.x, plus the [host prerequisites](docs/JAILER.md).
Obtain an uncompressed x86_64 guest kernel as described in [Kernels](docs/KERNELS.md).

Choose an unused UID/GID range before initializing. The range below is an
example; the data directory must have protected, root-owned ancestors.

```sh
sudo firemage direct -d /var/lib/firemage-lab \
  --jailer-uid-base 1000000 --jailer-uid-count 1024 init
sudo firemage direct -d /var/lib/firemage-lab doctor --strict
sudo firemage direct -d /var/lib/firemage-lab \
  kernel upload ./vmlinux --name linux --alias linux
sudo firemage direct -d /var/lib/firemage-lab vm create \
  --name hello --kernel linux --image docker.io/library/alpine:3 --size-mib 512 \
  --command '["/bin/sh","-c","echo hello from a microVM"]' --start
```

The Job runs in the foreground, echoes its console and returns its exit status.
`firemage direct -d /var/lib/firemage-lab dispose` removes that deployment.
For server setup, start with [Configuration](docs/CONFIG.md), bootstrap the first
administrator, then run `firemage serve`.

## Documentation

- Running VMs: [VM](docs/VM.md), [Jobs](docs/JOBS.md), [Persistent VMs](docs/VMS.md), [Userdata](docs/USERDATA.md), [Guest agent](docs/GUEST_AGENT.md), [Snapshots](docs/SNAPSHOTS.md)
- Networking: [Networks](docs/NETWORKS.md), [Egress](docs/EGRESS.md), [Monitoring](docs/MONITORING.md), [Hardware](docs/HARDWARE.md)
- Catalog: [Assets](docs/ASSETS.md), [Kernels](docs/KERNELS.md), [Synchronized mounts](docs/MOUNTS.md), [Services](docs/SERVICES.md)
- Operating: [CLI](docs/CLI.md), [Direct mode](docs/DIRECT.md), [Manifests](docs/MANIFESTS.md), [Configuration](docs/CONFIG.md), [Jailer](docs/JAILER.md), [Managed credentials](docs/CREDENTIALS.md), [Browser RUM](docs/RUM.md)

## Web UI

The server includes the web UI. On narrow screens, wide tables scroll within
their own area. Paginated tables remember the selected page size. Row chevrons
open details below the row; information icons explain settings and when changes
take effect. VM tabs retain their selected subtab.

## Building

Export `DEPENDENCY_INDEX` as a Cargo sparse index (crates.io's or a proxy's). With `just`, cargo-nextest and the targets and `wasm-bindgen` CLI that `ci/public/tools.sh` installs:

```sh
just cargo-build           # debug binary in target/debug/firemage
just cargo-check           # format, lint and tests
just cargo-build-release   # release binary with the embedded web UI in target/release
```

Native builds need static libc development libraries (`glibc-static` on Fedora) for the `firemage-guest` helper that the host embeds; `just` builds it first, and direct Cargo commands take it from `FIREMAGE_GUEST_BIN_PATH` after `just cargo-guest-build`.

The unsigned public build needs no proxy: `bash ci/public/tools.sh && bash ci/public/build.sh` builds the release binaries from crates.io into `target/public/` ([ci/public](ci/public/README.md)).
