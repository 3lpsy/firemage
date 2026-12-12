# Manifests

A manifest describes a deployment in TOML: VMs, catalog resources, mounts,
services, Secrets and credential bindings. Apply it through a server or directly
on the VM host:

| | `firemage direct -d DIR apply MANIFEST` | `firemage manifest apply MANIFEST` |
| --- | --- | --- |
| Where | In-process against a data directory on this host, see [Direct mode](DIRECT.md) | Through a server's API with the normal client configuration; the token must belong to an administrator |
| Local disks (`Asset::Local`) | Allowed | Refused |
| Outputs | `DIR/outputs/<vm>/<run>/<path>` | `--output-dir` (default `./outputs`) with the same layout |
| Flags | `--no-run`, `--from NAME`, `--quiet` | the same plus `--output-dir DIR`, `--timeout SECS` (per VM, default 3600) |

Both modes create or update resources by name, then run VMs in manifest order.
They stop on the first failure and preserve completed changes. `--no-run` updates
resources only; `--from NAME` selects the first VM to run, after resources have
been applied. Rerunning keeps resource IDs and VM run history.

Kernels retain immutable bytes. File-backed assets are replaced; URL assets can
skip downloading when their pin and recorded source match. VMs may be running,
paused or prepared: each change follows the [live-update rules](VM.md#live-updates).
A VM change its state cannot take is reported `pending`, saves nothing of that VM
and leaves it unstarted, while the rest of the manifest applies; stop the VM and
apply again. Prepared persistent root disks grow while stopped; other root source
changes require an explicit [rebuild](VMS.md#rebuild).

## Create and validate

```sh
firemage manifest init -f manifest.toml
firemage manifest add -f manifest.toml network network.toml
firemage manifest add -f manifest.toml vm builder.toml
firemage manifest validate manifest.toml
firemage manifest validate manifest.toml --print
```

`add` accepts kernels, assets, networks, upstream proxies, policies, Secrets,
credential providers, mounts, service maps and VMs. Use `--help` for each entry's
flags. `--inline` embeds a referenced document. `remove SECTION KEY` removes one
entry. These commands need no server or data directory.

Validation resolves files, merges bases and checks the document offline. It
cannot prove host grants or catalog access. `--print` outputs resolved TOML,
including interpolated environment values, but does not read Secret values.
Keep credentials in Secret declarations, never ordinary `${VARIABLE}` fields.

`add` and `remove` preserve interpolation inside strings but discard comments.
Templates outside strings cannot be preserved by those editors. Literal dollar
signs in added values still need escaping before the next load.

## Export

`firemage manifest export -d DIR -o OUT` reads a data directory and writes a
manifest with kernel, asset and VM files, without Secret values. Owned imported
resources retain source URLs, explicit routes, authentication Secret references
and configured digest/commit pins; floating sources remain unpinned. Uploaded
resources and kernels owned by another importer export as local bytes. Filenames use sanitized
names while declarations retain their catalog aliases.

Exports escape `$` as `$$` for manifest loading. A VM file imported directly with
`vm import --file` is not interpolated; convert `$$` back to `$` for that use.

## Git and authenticated URL assets

A Git asset uses `url` plus `git` settings. The authentication object contains
Secret names. Declare those Secrets in the manifest; name-only Secret entries
reference existing values.
For example:

```toml
[[assets]]
alias = "application"
url = "https://example.com/team/app.git"
connection = { route = { mode = "direct" } }
git = { reference = { kind = "branch", name = "main" }, submodules = false }
auth = { basic = { username_secret = "repo-user", password_secret = "repo-token" } }
```

A file URL additionally needs `filename` and may set `sha256`. Its `auth` settings
support custom headers, Basic authentication and AWS SigV4. See [Assets](ASSETS.md).
Repeated apply preserves an unchanged source's cache. VM attachments decide
whether preparation/start requires a fresh fetch through `refresh = "on_start"`.
Portable attachment documents also retain `install` and `directory_mode`; runtime
installation identities are assigned independently for each VM.

## Schema

`${NAME}` is expanded before parsing in the manifest and referenced TOML,
including comments. Unset variables fail with the filename. Write `$$` for a
literal dollar; shell `${X:-default}` becomes `$${X:-default}`. Values are escaped
inside TOML strings. Unquoted substitutions allow only letters, digits and
`_ - + . :`; use strings for other values.

Referenced document paths are relative to the manifest and must remain inside
its directory. Treat the directory as trusted input because any referenced file
can read the invoking process's environment. Kernel and asset bytes are not
interpolated. A VM's `userdata_file` is an interpolated per-run script; use an
asset plus `userdata_alias` for a script copied unchanged on every boot.

The example needs `inputs/source.tar.gz` and `prepare.sh` beside the manifest.
Replace the kernel URL and digest with a verified image:

```toml
version = 1

[[kernels]]
name = "vmlinux-6.1"
alias = "linux"
url = "https://kernels.example.com/vmlinux-6.1"
connection = { route = { mode = "direct" } }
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
proxy = { url = "http://proxy.example.com:3128", dns = "server" }

[[egress]]
alias = "publish"

[egress.policy.http]
port = 3128

[[egress.policy.http.rules]]            # the package registry, token injected by the proxy
connection = { route = { mode = "proxy", proxy = "corp" }, dns = "server" }
host = "registry.example.com"
scheme = "https"
methods = ["GET", "PUT"]

[egress.policy.http.rules.headers.Authorization]
secret = "registry-token"
prefix = "Bearer "

[[egress.policy.tunnels]]               # ssh to the release host: guest port 2222
connection = { route = { mode = "proxy", proxy = "corp" }, dns = "server" }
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
egress_policy_aliases = ["publish"]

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
network = { network = "build-net" }    # address and mac assigned, then kept
monitoring = { network = true, level = "metadata" }
```

```sh
export REGISTRY_TOKEN=... RUST_VERSION=1
firemage manifest validate build/manifest.toml
firemage direct -d ./data apply build/manifest.toml        # on this host
firemage manifest apply build/manifest.toml --output-dir out   # through a server
```

Networks, upstream proxies, egress policies and secrets may also be `{ file = "relative.toml" }` references to a document of the same shape; VMs take `file =`, an inline `config`, or a shared `base` (below).

An HTTP allow rule can opt into WebSockets with `websocket = { idle_timeout_secs = 300 }`.
Omitting it disables upgrades. Export and both apply modes preserve the setting;
the rule's `connection` selects the route and destination DNS. See [WebSockets](EGRESS.md#websockets).

### Secrets

`[[secrets]]` declares the vault names the manifest uses and where each value comes from:

```toml
secrets = [
  { name = "registry-token", env = "REGISTRY_TOKEN" },  # the environment, on every apply
  { name = "deploy-key", file = "${DEPLOY_KEY_PATH}" },  # a file, on every apply
  { name = "forge-token" },                              # must already exist
  { file = "common/secrets.toml" },                      # holds `secrets = [...]`
]
```

- `env`, value `file` and remote `source` are exclusive. A value `file` is absolute or relative to the file that declares it, read as UTF-8 text up to 64 KiB with its bytes kept exactly (a key keeps its final newline), and never logged. It is read with your permissions, like `env`, so treat a manifest like a script.
- An entry with no value source must already exist for the caller, for example from `firemage secret set`. Apply reads every value and checks every such name before the first write, and names all missing ones. Such entries also avoid re-uploading the same value on every apply.
- `{ file = "..." }` alone references a declaration file of the same shape. Its entries cannot reference further files.
- `manifest add secret NAME [--env VAR | --value-file PATH]` adds one entry; `manifest add secret --file FILE [--inline]` references a declaration file or copies its entries. Export writes `env = "FIREMAGE_SECRET_<NAME>"` for every stored secret.

Vault-backed declarations use source references instead of `env` or value files:

```toml
[[secrets]]
name = "release-token"
source = { provider = "vault", engine = "v2", mount = "secret", path = "build/release", field = "token" }
```

Declare the provider in `credential_providers`, inline or by `file`, and its
bootstrap Secrets. Apply orders dependencies and rejects cycles. See
[Vault sources](CREDENTIALS.md#vault-sources) for provider fields and caching.

### Shared VM settings

VMs that differ in a few fields share one partial document through `base`; `config` is merged over it and `append` extends its arrays:

```toml
[[vms]]
base = "common/agent-vm.toml"           # a partial VM document
[vms.config.vm]                         # merged over the base
name = "agent-one"
memory_mib = 8192
network.address = "10.77.40.4"
environment.AGENT_PROJECT = "one"
[vms.append]                            # arrays concatenated after the merge
mounts = [{ name = "home-one", guest_path = "/home/agent", direction = "bidirectional" }]
```

- Tables merge key by key at every depth; any other value in `config`, arrays included, replaces the base value. The result must be a complete VM document and is validated as usual.
- Every leaf of `append` must be an array; it is concatenated onto the merged value at the same path, which is created when absent.
- A base key cannot be removed. Tagged values such as `rootfs` merge field by field, so switching `rootfs.kind` needs a base without kind-specific fields.
- `base` and `file` are exclusive, `base` needs `config.vm.name` (the entry's key for `remove` and duplicate checks), and only `base` takes `append`. A base cannot name another base.
- The base is interpolated as a referenced file; `outputs`, `overrides` and `userdata_file` stay per entry, and relative local disk paths stay manifest-relative. Export writes complete `vms/*.toml` files, never `base`.

### Existing deployments

Files written before 0.22 may contain unescaped `$` in referenced TOML. Check
them before loading with the current interpolation rules. Names created before
0.23 can remain on existing objects, but new resources must follow the
[alias rules](CLI.md#conventions). Offline validation warns about legacy names;
applying to a new data directory cannot reuse an old object's exemption.

Before upgrading legacy outbound definitions, follow the
[0.32 migration procedure](CONFIG.md#migrating-legacy-outbound-routes).
Use explicit `connection` tables for new routes and `egress_policy_aliases` for
ordered VM attachments. [Egress](EGRESS.md#ordered-attachments) covers precedence,
SOCKS activation and list replacement.

## Applying through a server

`manifest apply` validates the document, checks existing Secret references, has
the server preflight it with the values and files it will upload counted as
present, then uploads stored values and file-backed kernels/assets and posts the
resolved manifest with `start: []`. A manifest the server would refuse changes no
Secret or asset. The server checks ownership and applies resources in
dependency order, including remote Secret sources and their providers.

The CLI starts VMs in order, echoes the serial console unless `--quiet`, waits
for completion and copies outputs. `--timeout` bounds each VM run. Ctrl-C stops
the current VM and exits 130; an in-progress start is allowed to settle before
Stop is sent. A failed apply keeps the completed changes so it can be retried.

What the server takes by reference and what it creates from the document:

| Section | Must already exist for the caller | Created or replaced from the document |
| --- | --- | --- |
| `kernels` | `{name, alias}`: the name exists; its alias is aligned | `{name, alias, url, sha256}`: imported when absent; changed retained source/connection triggers reimport, which replaces changed bytes under the same name and alias. A `url` always carries its `sha256`. A `file =` kernel is uploaded by the CLI first and posted as a reference |
| `assets` | `{alias}`: in the caller's library, untouched | `{alias, filename, url, sha256}`: imported when absent, replaced when the pin or retained source/connection differs, otherwise `unchanged` without a download; a `url` always carries its `sha256`. A `file =` asset is uploaded or replaced by the CLI first |
| `secrets` | stored names; the CLI uploads `env` and `file` values before posting | declared Vault source references, in dependency order |
| `networks` | | upserted by name; a referenced network keeps its definition |
| `upstream_proxies` | | upserted by alias at the current revision |
| `egress` | each `connection.route.proxy` names an owned proxy | upserted by alias |
| `service_maps` | named TLS secrets | upserted by alias, retaining route IDs by name |
| `credential_providers`, `mounts` | referenced Secrets, providers and host grants | created or updated by name |
| `identities` | matching imported purpose and fingerprint | no private-key import |
| `server_trust`, `identity_bindings` | owned credentials and exact trust references | trust records and VM grants |
| `vms` | | imported, or converged when a VM of that name exists; an unchanged VM is not rewritten |

Network names are unique across accounts: a name held by another account fails preflight instead of failing halfway through.

### `POST /v1/manifests/apply`

Administrator only. Request: `{"document": {...}, "start": ["rust-build"]}` where `document` is the resolved manifest (`secrets` lists names, `secret_sources` maps remote sources; local `file` references are rejected) and `start` lists the VMs to start afterwards in order with their entry's `overrides`; `[]` only converges the catalog, omitted starts every VM. The body is capped at 8 MiB, each VM document at 1 MiB, each section at 256 entries.

Response `200`: per section (`kernels`, `assets`, `networks`, `upstream_proxies`, `egress`, `credential_providers`, `mounts`, `service_maps`, `vms`) a list of `{key, id, action, run}` with `action` one of `created`, `updated`, `unchanged`, or for a VM `pending`; a started Job carries `run: {id, number}`. A VM entry also lists the `fields` that changed or, when pending, still wait, sets `live: true` when they applied to a running, paused or prepared VM, and gives a pending VM's `reason`. Each is omitted when empty. A pending VM named in `start` fails the `start` section before any VM starts. A restart-only change to a VM that is not stopped is a pending entry, not a 400.

| Status | When |
| --- | --- |
| 400 | invalid document, unknown key/start name, an unsupported resource edit, or a start of a pending VM |
| 401, 403 | no credentials, not an administrator |
| 404 | a referenced secret, asset, kernel or upstream proxy is not in the caller's library (nothing applied) |
| 409 | catalog revision conflict |

Every error body is `{"error", "applied", "failed"}`: `applied` has the shape of the success response for what landed before the failure, `failed` is `{section, key}` when one resource caused it. Nothing is rolled back; posting again converges.

### `POST /v1/manifests/preflight`

Administrator only. Runs apply's checks and writes nothing. Request: `{"document": {...}, "pending": {"secrets": [...], "assets": [...], "kernels": [...]}}`, where `pending` lists the secret names, asset aliases and kernel names the client uploads before applying; each must be a reference of the document. Those count as present. Response `204`; errors carry apply's statuses in an `{"error"}` body.

### `POST /v1/manifests/bundle/plan` and `/bundle/apply`

Administrator only. The server renders a manifest directory sent as JSON, for clients that
hold the files but not the CLI: `{"manifest": "web.toml", "files": {"web.toml": "<base64>",
"common/network.toml": "<base64>"}, "variables": {"IMAGE": "..."}, "rebuild": false}`.
`files` keys are relative paths and `manifest` is one of them. `${VAR}` reads only
`variables`, never the server's environment, and an unset one fails. No secret value
travels: an `env` or `file` secret only names a secret that must already exist, while
`source` secrets work as in a document. File-backed kernels and assets take their bytes
from `files`. At most 1024 files and 8 MiB decoded.

`plan` writes nothing and returns `{"differences": [{"section", "key", "action", "fields"}],
"pending": [{"section", "key", "fields", "reason"}], "secrets": [...], "truncated"}`.
`action` is `created` or `updated`; an upload whose bytes or filename differ from the stored
asset is an `assets` difference, and a kernel upload only when the name is absent. A change
the VM's state would defer is listed in `pending`, not `differences`. When a later section
needs an id that only an earlier creation yields, the plan stops there with `truncated: true`.
`secrets` names every secret the document requires. A converged bundle has no differences.

`apply` stores changed uploads after a clean preflight (an existing asset keeps its id), then
applies the document with nothing started. Uploads appear as `assets` or `kernels` entries.
Responses and errors are `POST /v1/manifests/apply`'s.

## Outputs

After the VM stops the CLI copies declared outputs to `<output-dir>/<vm-name>/<run-number>/<path>` for Jobs and `<output-dir>/<vm-name>/<path>` for Persistent VMs (directories it creates `0700`, files `0600`). A missing required output exits 1; optional ones are skipped; a VM that ended `failed` or was interrupted skips outputs. Each VM also ends with one JSON summary line on stderr (`vm`, `name`, `state`, `run`, `exit_code`, `outputs`).

Directory symlinks beneath the selected output base are rejected. Existing output
files are replaced atomically without following leaf symlinks or modifying other
hard links to the previous file.

## Service maps

`[[service_maps]]` accepts inline definitions or `file = "service.toml"`.
`manifest add service-map FILE [--inline]` adds one. Portable VM documents attach
routes with `services = [{ name = "web", route = "app" }]`. Each route targets
one VM. Apply retains route IDs by name, checks host grants and resolves named
TLS secrets. Obsolete bindings on included VMs are detached before catalog
updates, in the same edit as each VM's other changes, so routes can be removed or
moved between those VMs in any order. A pending VM keeps its routes, so removing
or moving one of them fails until that VM stops.
Bindings to VMs outside the manifest remain protected. Declare secret names in
`[[secrets]]`; exports omit secret values.
See [Services](SERVICES.md) for listener and backend TLS options.

## Managed credentials

`identities` reference already-imported credentials by alias, purpose and SHA-256 fingerprint. Private keys and unlock passphrases do not belong in manifests. `server_trust` carries public trust input and fingerprint pins. An existing trust must match its host, port, mode, material and fingerprints; a trust that differs only in its connection is updated in place and its workers restart. `identity_bindings` grants credentials to a VM by name:

```toml
[[identities]]
alias = "signing"
purpose = "git_signing"
fingerprint = "SHA256:replace-with-the-imported-key-fingerprint"

[[identity_bindings]]
vm = "agent"

[[identity_bindings.bindings]]
identity_id = "signing"
alias = "git"
purpose = "git_signing"
configure_git = true
```

Within manifests, `identity_id` and `trust_id` hold catalog aliases; the API resolves them to IDs before publication. SSH bindings include `ssh.trust_id`, `ssh.remote_users` and optional `ssh.require_host_bound`, which defaults to `true`. HTTPS egress rules refer to `client_identity.identity_id` and optional `client_identity.server_trust_id`. Put credential-bearing rules in a named egress policy, not inline VM egress.

An omitted VM binding entry leaves its grants unchanged. An explicit `bindings = []` revokes them. Reapplying unchanged grants preserves their workers and manual unlocks. A rotated key or changed server trust pin stops the apply before publishing new grants; update the manifest after reviewing the change. Exports preserve exact enrolled trust, including whether a key is a host key or a certificate authority. See [Managed credentials](CREDENTIALS.md).
