# Manifests

A manifest is one TOML file describing kernels, assets, secrets, networks, upstream proxies, egress policies and VMs. Two commands apply it, with the same schema and the same idempotent semantics:

| | `firemage direct -d DIR apply MANIFEST` | `firemage manifest apply MANIFEST` |
| --- | --- | --- |
| Where | In-process against a data directory on this host, see [Direct mode](DIRECT.md) | Through a server's API with the normal client configuration; the token must belong to an administrator |
| Local disks (`Asset::Local`) | Allowed | Refused |
| Outputs | `DIR/outputs/<vm>/<run>/<path>` | `--output-dir` (default `./outputs`) with the same layout |
| Flags | `--no-run`, `--from NAME`, `--quiet` | the same plus `--output-dir DIR`, `--timeout SECS` (per VM, default 3600) |

Both upsert every resource by name or alias, then run the VMs in manifest order, stop at the first non-zero exit and make it their own exit code (the table in [Direct mode](DIRECT.md#running)); `--from NAME` resumes after a fix and `--no-run` only converges the catalog. Rerunning is safe: kernels keep their bytes (only the alias is aligned), assets are replaced in place, networks, proxies and policies are updated at their current revision, and a VM of the same name is replaced through the edit rules, keeping its id, address and run history.

`manifest init`, `manifest add kernel|asset|network|upstream-proxy|egress|secret|vm`, `manifest remove SECTION KEY` and `manifest validate` build and check a manifest without a data directory or server (`add kernel|asset` take `--path FILE` or `--download URL --sha256 HASH`, fetched at apply time, and a downloaded asset also needs `--filename`; `--inline` copies a document into the manifest); `manifest export -d DIR -o OUT` writes a manifest plus `kernels/`, `assets/` and `vms/` from a data directory, without secret values.

## Schema

`${NAME}` anywhere in the file is replaced from the environment before parsing and every referenced variable must be set; `$$` is one literal dollar. Secret values are read from the variables named under `[[secrets]]` and never stored. `file =` paths are relative to the manifest and must stay inside its directory; a VM's `userdata_file` is a shell script next to the manifest, interpolated the same way, used as the run's userdata override. Document formats: [VMs](VMS.md), [Networks](NETWORKS.md), [Egress](EGRESS.md), [Userdata](USERDATA.md).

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
firemage direct -d ./data apply build/manifest.toml        # on this host
firemage manifest apply build/manifest.toml --output-dir out   # through a server
```

Networks, upstream proxies and egress policies may also be `{ file = "relative.toml" }` references to a document of the same shape; VMs take `file =` or an inline `config`.

## Applying through a server

`manifest apply` loads and validates the manifest, pushes every `[[secrets]]` value with the secret API, uploads `file =` kernels (kept when the name exists) and assets (replaced in place), then posts the resolved document to `POST /v1/manifests/apply` with `start: []`. The server preflights every reference against the caller's own library and applies in dependency order. The CLI then starts each VM in order through the actions route and follows it: it echoes the serial console (`--quiet` disables), waits until the VM stops or `--timeout` passes, and copies the declared outputs. Ctrl-C stops the running VM and exits 130; during a start it waits for the start to settle, then stops the VM.

What the server takes by reference and what it creates from the document:

| Section | Must already exist for the caller | Created or replaced from the document |
| --- | --- | --- |
| `kernels` | `{name, alias}`: the name exists; its alias is aligned | `{name, alias, url, sha256}`: imported when absent, kept otherwise; a `url` always carries its `sha256`. A `file =` kernel is uploaded by the CLI first and posted as a reference |
| `assets` | `{alias}`: in the caller's library, untouched | `{alias, filename, url, sha256}`: imported when absent; a `url` always carries its `sha256`. A `file =` asset is uploaded or replaced by the CLI first |
| `secrets` | every name; the CLI stores the values before posting | never |
| `networks` | | upserted by name; a referenced network keeps its definition |
| `upstream_proxies` | | upserted by alias at the current revision |
| `egress` | `upstream_proxy` may name a proxy of the caller's catalog | upserted by alias |
| `vms` | | imported, or replaced when a VM of that name exists |

Network names are unique across accounts: a name held by another account fails preflight instead of failing halfway through.

### `POST /v1/manifests/apply`

Administrator only. Request: `{"document": {...}, "start": ["rust-build"]}` where `document` is the resolved manifest (`secrets` is a list of names; `file` keys are rejected) and `start` lists the VMs to start afterwards in order with their entry's `overrides`; `[]` only converges the catalog, omitted starts every VM. The body is capped at 8 MiB, each VM document at 1 MiB, each section at 256 entries.

Response `200`: per section (`kernels`, `assets`, `networks`, `upstream_proxies`, `egress`, `vms`) a list of `{key, id, action, run}` with `action` one of `created`, `updated`, `unchanged`; a started Job carries `run: {id, number}`.

| Status | When |
| --- | --- |
| 400 | invalid document, unknown key, a `start` name that is unknown or listed twice, a resource the runtime refuses (a running VM, a referenced network changing definition) |
| 401, 403 | no credentials, not an administrator |
| 404 | a referenced secret, asset, kernel or upstream proxy is not in the caller's library (nothing applied) |
| 409 | catalog revision conflict |

Every error body is `{"error", "applied", "failed"}`: `applied` has the shape of the success response for what landed before the failure, `failed` is `{section, key}` when one resource caused it. Nothing is rolled back; posting again converges.

## Outputs

After the VM stops the CLI copies declared outputs to `<output-dir>/<vm-name>/<run-number>/<path>` for Jobs and `<output-dir>/<vm-name>/<path>` for Persistent VMs (directories it creates `0700`, files `0600`). A missing required output exits 1; optional ones are skipped; a VM that ended `failed` or was interrupted skips outputs. Each VM also ends with one JSON summary line on stderr (`vm`, `name`, `state`, `run`, `exit_code`, `outputs`).

`.forgejo/workflows/example-api-manifest.yml` is a reference workflow applying `ci/internal/example/manifest.toml` against a server; `example-direct-manifest.yml` applies the same file with `direct apply`.
