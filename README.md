# Firemage

**Status**: Work In Progress / Proof of Concept

Firemage manages Firecracker microVMs through one binary, an HTTP JSON API, a CLI, and a desktop web UI.

- Launch OCI images or local and remote VM assets with TOML configuration.
- Control VM lifecycle, snapshots, boot files, environment, and userdata.
- Restrict guest networking with HTTP/TLS policies, credential injection, and TCP tunnels.
- Use jailed host isolation by default, with explicit opt-in for trusted workloads.

Documentation: [CLI](docs/CLI.md), [server configuration](docs/CONFIG.md), [direct mode](docs/DIRECT.md), [VMs](docs/VMS.md), [Jobs](docs/JOBS.md), [assets](docs/ASSETS.md), [snapshots](docs/SNAPSHOTS.md), [networks](docs/NETWORKS.md), [egress](docs/EGRESS.md), [kernels](docs/KERNELS.md), [monitoring](docs/MONITORING.md), [guest agent](docs/GUEST_AGENT.md), [jailer](docs/JAILER.md), [userdata](docs/USERDATA.md).

Linux with KVM is required to run VMs. Jailed operation also requires the Firecracker jailer, cgroup v2, and a reserved host UID/GID range.

To build, copy `.env.example` to `.env` and set `FIREMAGE_DEPENDENCY_INDEX` to your Cargo dependency proxy's HTTPS sparse index. Install `just` and Docker or Podman, then run:

```sh
just docker-build
just docker-verify
just docker-release
```

Builds reuse `target/podman` and copy the binary to `dist/firemage`. Release builds embed the web UI. Public source snapshots omit private deployment workflows and their checks.

**Security Warning**: This application has not undergone a third party security review. It is not recommended to deploy the server on adversarial or public networks.

The host embeds the static `firemage-guest` helper for optional Web Terminal
sessions. Release downloads also provide the helper for custom guest images.
Native builds need static libc development libraries, such as `glibc-static`
on Fedora. `just` builds the helper before the host; for direct Cargo commands,
run `just guest-build` and export its output as `FIREMAGE_GUEST_BIN_PATH`.
