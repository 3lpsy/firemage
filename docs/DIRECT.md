# Direct mode

`firemage direct` runs VMs on the current host without a server: one process opens a self-contained data directory, does the work, and exits.

There are no users or tokens; the directory has one fixed owner, `direct`. It suits CI jobs and single-operator hosts. The web UI, live-VM snapshots and the raw Firecracker API stay with `firemage serve`, see [Configuration](CONFIG.md).

## The data directory

```sh
firemage direct -d ./build init                         # creates ./build with firemage.toml
firemage direct -d ./build --jailer-uid-base 100000 --jailer-uid-count 1000 init
firemage direct -d ./build check --strict               # exits 1 on any preflight finding
```

Server settings go before the verb and are merged over the directory's `firemage.toml`; `-d` may be relative. `init` writes the file, the SQLite database and the secrets key, and derives `data_dir`, `kernel_dir` and `asset_dir` from the directory so it can be moved or restored from a cache. `serve --config DIR/firemage.toml` can open the same directory later, but not at the same time: `server.lock` excludes a second process.

Layout: `firemage.toml`, `secrets.key`, `firemage.db`, `server.lock`, `kernels/`, `assets/files/`, `vms/<id>/`, `sockets/`, `egress/`, `jailer/`, `snapshots/`, `outputs/`. Only cgroups, TAP devices and nftables tables live outside it, created per start and removed by stop and `dispose`.

## Verbs

Everything in [CLI](CLI.md) except server-only operations works under `direct -d DIR`: `kernel`, `asset`, `network`, `egress`, `upstream-proxy`, `secret`, `snapshot` (library verbs), `activity`, `host`, and `vm` with `list|get|create|import|export|update|delete|duplicate|start|stop|refresh|logs|launch-plan`, `vm run`, `vm file`, `vm attachment`, `vm egress`, `vm network`. Not available, since they need a live VMM in another process: `vm pause|resume|shutdown|prepare|launch|metadata|wait|api`, every `vm snapshot` verb, `user`, `apitoken`, `config`, `login`.

Direct-only: `init`, `check [--strict]`, `apply MANIFEST [--no-run] [--from NAME] [--quiet]`, `dispose [--yes] [--force]`.

## Running

`vm start ID` (also `vm create --start` and `apply`) stays in the foreground: the guest console is echoed to stdout (`--quiet` disables it), the record refreshes every second, and the command ends when the VM stops.

| Outcome | Exit code |
| --- | --- |
| Job finished and the guest wrote `firemage/output/exit-code` | that code |
| Job finished without an exit code | 255 |
| Persistent VM halted | 0 |
| VM failed, a required output is missing, preflight or runtime error | 1 |
| Ctrl-C or SIGTERM; the VM is stopped cleanly first | 130 |

One VM runs at a time. Each Job start is a new numbered run with its own disk clone under `vms/<id>/runs/<run>/`; earlier runs stay until `vm run delete`, and `--run` scopes `vm logs`, `vm file` and `vm network`. Guest files named with `--output PATH` (or `--optional-output`) are copied after the VM stops to `outputs/<vm-name>/<run-number>/PATH`; a missing required output exits 1. A build, for example, declares `--output target/release/app` and finds it at `outputs/rust-build/1/target/release/app`. The foreground process also ends with one JSON summary line on stderr: `vm`, `name`, `state`, `run`, `exit_code`, `outputs`, plus `network_rows` and `denied` when monitoring was on.

## Manifests

`apply` upserts every resource of one TOML file by name or alias and then runs its VMs in order, stopping at the first non-zero exit, which becomes its own exit code; `--from NAME` resumes after a fix and `--no-run` only converges the catalog. Rerunning is safe: kernels keep their bytes (only the alias is aligned), assets are replaced in place, networks, proxies and policies are updated at their current revision, and a VM of the same name is replaced through the edit rules, keeping its id, address and run history.

`${NAME}` anywhere in the file is replaced from the environment before parsing and every referenced variable must be set; `$$` is one literal dollar. Secret values are read from the variables named under `[[secrets]]` and never stored. `file =` paths are relative to the manifest and must stay inside its directory.

```toml
version = 1

[[kernels]]
name = "vmlinux-6.1"
alias = "linux"
url = "https://kernels.example.com/vmlinux-6.1"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"

[[assets]]                              # the source tree with vendored dependencies
alias = "source"
filename = "source.tar.gz"
file = "inputs/source.tar.gz"

[[secrets]]
name = "registry-token"
env = "REGISTRY_TOKEN"

[[networks]]
name = "build-net"
subnet = "10.77.1.0/29"
gateway = "10.77.1.1"
policy = { mode = "firemage-only" }     # guests reach only the gateway's listeners

[[upstream_proxies]]
alias = "corp"
proxy = { url = "http://proxy.example.com:3128" }

[[egress]]
alias = "publish"
upstream_proxy = "corp"

[egress.policy.http]
port = 3128

[[egress.policy.http.rules]]            # the package registry, token injected by the proxy
host = "registry.example.com"
scheme = "https"
methods = ["GET", "PUT"]

[egress.policy.http.rules.headers.Authorization]
secret = "registry-token"
prefix = "Bearer "

[[egress.policy.tunnels]]               # ssh to the release host: guest port 2222
name = "release"
listen_port = 2222
target_host = "releases.example.com"
target_port = 22

[[vms]]
userdata_file = "prepare.sh"            # unpacks the source before the workload
outputs = [{ path = "target/release/app" }, { path = "build.log", optional = true }]

[vms.config]
version = 1
kernel_alias = "linux"
egress_policy_alias = "publish"

[[vms.config.attachments]]
alias = "source"
destination = "/opt/source.tar.gz"

[vms.config.vm]
name = "rust-build"
kind = "job"
vcpus = 4
memory_mib = 8192
rootfs = { kind = "oci", image = "docker.io/library/rust:${RUST_VERSION}", size_mib = 16384 }
workload = { command = ["/bin/sh", "-c", "cd /workspace && cargo build --release --offline"] }
network = { network = "build-net", address = "10.77.1.2", mac = "02:fc:00:00:01:02" }
monitoring = { network = true, level = "metadata" }
```

```sh
export REGISTRY_TOKEN=... RUST_VERSION=1
firemage manifest validate build/manifest.toml
firemage direct -d ./data apply build/manifest.toml
```

`manifest init`, `manifest add kernel|asset|network|upstream-proxy|egress|secret|vm`, `manifest remove SECTION KEY` and `manifest validate` build and check a manifest without a data directory (`add kernel --download URL --sha256` and `add asset --download` fetch at apply time; `--inline` copies a document into the manifest); `manifest export -d DIR -o OUT` writes a manifest plus `kernels/`, `assets/` and `vms/` from an existing directory, without secret values. Document formats: [VMs](VMS.md), [Networks](NETWORKS.md), [Egress](EGRESS.md), [Userdata](USERDATA.md).

## Preflight

| Check | When | Requirement |
| --- | --- | --- |
| `kvm` | always | `/dev/kvm` readable and writable |
| `firecracker` | always | executable on a root-owned protected path; named `firecracker` for jailed VMs |
| `mkfs.ext4`, `debugfs` | always | on PATH (`debugfs` is a warning; without it guest files and exit codes cannot be read) |
| `root`, `jailer`, `cgroup2` | jailed VMs | euid 0, the jailer, a reserved uid range, cgroup v2 writable, see [Jailer](JAILER.md) |
| `net-admin` | networked VMs | `CAP_NET_ADMIN`, `/dev/net/tun`, `ip` and `nft` |
| `egress` | egress policies | `egress/` writable |
| `net-raw`, `nflog`, `nft-log-group` | monitored VMs | `CAP_NET_RAW`, an nflog bind, a netdev log rule (warnings otherwise, see [Monitoring](MONITORING.md)) |
| `trusted` | trusted VMs | `--allow-trusted-vms` |
| `local-roots` | local disks | `--local-asset-roots` exist, root-owned when jailed |

`vm start`, `vm create --start` and `apply` fail on any failing finding before touching state; `init`, `check` and the catalog verbs print findings as warnings, and `check --strict` exits 1 on any of them.

## Dispose

`dispose` is the last step of a job. It stops live VMs, kills Firecracker processes still bound to `sockets/*.sock`, stops network captures, removes TAP devices, nftables tables and empty cgroups for every VM, lists configured paths outside the directory (never touched), and deletes the directory.

```sh
firemage direct -d ./data dispose --yes
```

It refuses `/`, the home directory, the current directory or any of its parents, symlinks, and a directory without `firemage.toml` unless `--force`; it asks for confirmation without `--yes`; and it fails while another process holds the lock. Jailed VMs leave a root-owned directory, so disposing needs root, as running did. A missing directory is not an error, which keeps a cleanup step idempotent. A SIGKILLed `direct` leaves a VM without egress or capture until the next `direct` command reconciles it or `dispose` removes it.
