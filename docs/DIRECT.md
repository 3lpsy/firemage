# Direct mode

`firemage direct` runs VMs on the current host without a server. One process owns
a self-contained data directory, runs the work and exits. There are no users or
tokens; the fixed owner is `direct`. Use it for CI jobs and single-operator hosts.
The web UI and live-VM management require `firemage serve`.

## The data directory

```sh
firemage direct -d /var/lib/firemage-build init
firemage direct -d /var/lib/firemage-build doctor --strict
```

Put server flags before the verb. They override the directory's `firemage.toml`.
`-d` may be relative, but jailed VMs require the directory and every ancestor to
be root-owned and not group/world writable. Use `/var/lib`, not a home directory
or checkout. Jailer UID ranges and other settings follow [Configuration](CONFIG.md).

`init` creates configuration, the database and secrets key. Kernels, assets, VM
disks, snapshots and outputs live beneath the directory. TAP devices, nftables
rules and cgroups live outside it and are cleaned up at stop or disposal.
Mount sources also remain outside and are never deleted by disposal.

`serve --config DIR/firemage.toml` can use the same data later. The `server.lock`
prevents concurrent access, including a second direct command during a run.
`doctor` is the exception: it reads configuration without opening the database.

## Commands

Use the catalog, VM lifecycle, file, mount and service commands from
[CLI](CLI.md) under `direct -d DIR`. Server administration, remote mount sources,
shell sessions and live-VM operations such as pause, shutdown and snapshot capture
require `serve`. Snapshot library commands work in direct mode.

Direct-only commands are `init`, `doctor`, `apply` and `dispose`.
A VM with `workload.tty` runs but cannot be attached. Its raw terminal output
reaches the console unless `tty_serial = false`; full-screen programs may render
poorly there.

## Running

`vm start ID`, `vm create --start` and `apply` run in the foreground, one VM at a
time. They echo the guest console unless `--quiet` is set and return when the
VM stops.

| Outcome | Exit code |
| --- | --- |
| Job finished with `/firemage/output/exit-code` | Workload's code |
| Job finished without an exit code | 255 |
| Persistent VM halted | 0 |
| VM failure, required output missing, preflight or runtime error | 1 |
| Ctrl-C or SIGTERM, after stopping the VM | 130 |

Each Job start creates a numbered run. Prior runs remain until deleted or pruned
by `keep_latest`; use `--run` with logs, file and network commands to select one.

`--output PATH` copies a guest file after stop to
`outputs/<vm-name>/<run-number>/PATH`. A missing required output fails the command;
use `--optional-output` when absence is acceptable. Each output is capped at
64 MiB. For example, `--output target/release/app` on `rust-build` writes
`outputs/rust-build/1/target/release/app` for its first run.

The last JSON line on stderr summarizes `vm`, `name`, `state`, `run`, `exit_code`
and `outputs`. Monitoring adds `network_rows` and `denied`. Warnings also use
stderr but never start with `{`.

## Synchronized mounts

Local directories and AWS/Garage sources follow the same host policy and
confinement as server mode. Configure `[server.mount_policy]` in `firemage.toml`,
or pass `FIREMAGE_MOUNT_POLICY` as TOML during `init` to persist it. Sources are
denied by default. See [Mounts](MOUNTS.md) for authorization and guest requirements.

```sh
firemage direct -d /var/lib/firemage-build mount create --file project-mount.toml
firemage direct -d /var/lib/firemage-build mount attachments builder --file attachments.toml
firemage direct -d /var/lib/firemage-build vm start builder
```

Mounts synchronize in the background by default. Set `startup = "blocking"` on
an attachment to wait for its initial contents before userdata and the workload.
Firemage prepares every guest root and binding before releasing boot.

Workers run for the foreground VM's lifetime. Ctrl-C stops the VM and workers.
If the supervisor is killed, the next direct command stops orphaned mounted VMs
before admitting work. Restarting reconciles the current source. Remote CLI
sources require server mode.

## Published services

Configure `[server.service_map_policy]` to grant listener addresses, ports and
modes. `service-map` and `vm service` follow server-mode catalog and attachment
rules. Forwarding workers run only during the foreground VM run. Each new Job run
gets fresh targets. See [Services](SERVICES.md).

## Manifests

`apply MANIFEST` updates resources by name or alias, then runs VMs in order.
It stops at the first nonzero exit and returns that code. `--from NAME` resumes
from a selected VM; `--no-run` updates definitions without starting them.

The same file works with `firemage manifest apply` through a server. Direct mode
also permits local disk assets. Resource connections must explicitly select
Direct or an outbound proxy. See [Manifests](MANIFESTS.md) for schema, interpolation
and reference resolution.

## Preflight

Starts and `apply` check the host before changing state and refuse failing
findings. `init`, catalog commands and `host` print findings as warnings.
`doctor` lists checks and fixes; it exits 1 on failure or, with `--strict`, on a
warning. See [Host doctor](CLI.md#host-doctor).

## Dispose

```sh
firemage direct -d /var/lib/firemage-build dispose --yes
```

`dispose` stops VMs and captures, removes their host networking and cgroups, and
deletes the data directory. It lists configured external paths and leaves them
untouched. Jailed deployments require root for cleanup.

It refuses symlinks, `/`, top-level directories, the home or current directory,
and their parents. A directory without `firemage.toml` requires `--force` and
must contain `firemage.db` or `server.lock`. It asks for confirmation without
`--yes` and fails while another process owns the lock. A missing directory is
already disposed and succeeds.
