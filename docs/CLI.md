# CLI

The `firemage` command drives a server over its HTTP API; the same verbs run without a server under `firemage direct`, see [Direct mode](DIRECT.md).

## Conventions

- Every argument that names a resource accepts its id or the name people know it by: a VM name, a network name, a kernel name, an asset, policy, proxy or snapshot alias, or a mount or credential-provider name. An ambiguous name is an error. User references in mount grants require UUIDs.
- Names and aliases (VM, network, secret, mount, credential provider, service map and route, asset, kernel alias, snapshot, egress policy, upstream proxy, hardware device) are 1-63 letters, digits or dashes, start and end with a letter or digit, and never look like an ID. Names stored before 0.23 keep working and can be kept on edit; new and renamed ones follow the rule.
- `--run` on run-scoped verbs takes a run id, a run number, `latest` or `first`.
- Create verbs take field flags or `--file DOC.toml`. `--replace` converges on an existing name or alias instead of failing, so a script can rerun; without it, an existing name is an error. Mount, credential-provider and Git asset creation have no `--replace`; use revision-checked updates or manifest apply to converge those resources.
- Output is JSON on stdout, errors on stderr, exit 1 on failure; `doctor` prints a table unless `--json`. `vm wait --exit-code`, `vm start --wait --exit-code` and direct `vm start` exit with the guest's own exit code, see [Jobs](JOBS.md). `vm shell` exits with the remote status and uses 255 for every Firemage-side failure (see below).
- Destructive operations that require confirmation accept `--yes`; consult the command help before scripting deletion.
- Verbs print warnings and errors to stderr; `RUST_LOG=info` or `RUST_LOG=debug` shows more, see [Logging](CONFIG.md#logging).

## Authentication

| Setting | Option | Environment |
| --- | --- | --- |
| Named server profile | `-s`, `--server` | `FIREMAGE_SERVER` |
| Server URL (HTTPS off loopback) | `--url` | `FIREMAGE_URL` |
| Private CA for the server | `--ca-cert` | `FIREMAGE_CA_CERT` |
| Unix socket transport | `--client-socket` | `FIREMAGE_CLIENT_SOCKET` |
| Login name and password from stdin | `--username`, `--password-stdin` | `FIREMAGE_USERNAME`, `FIREMAGE_PASSWORD_STDIN` |
| OIDC device login | `--oidc` | `FIREMAGE_OIDC` |
| Local OIDC transport TOML | `--client-oidc` | `FIREMAGE_CLIENT_OIDC` |
| Session token | `--authtoken` | `FIREMAGE_AUTHTOKEN` |
| API token | `--apitoken` | `FIREMAGE_APITOKEN` |
| Credential file | `--auth-token-path` | `FIREMAGE_AUTH_TOKEN_PATH` |

`login` saves the selected server's settings and a private session file next to
the configuration. Sessions refresh within five minutes of expiry; an already
expired session is refused locally. `login --refresh` and `authtoken --refresh`
rotate a saved session and write it back under its file lock. A fresh `authtoken`
prints a session token without saving it. Password and OIDC logins authenticate
anew, without attaching an API key already stored in the profile.
An interrupted session save is refused until a fresh login to that profile repairs it.

`logout` revokes a session without refreshing it, then deletes its saved file
only if it still holds the revoked token. An expired saved session is deleted
locally. A failed revoke leaves the file; a token supplied inline leaves saved
session files alone. API tokens use `apitoken delete`, not `logout`.

For unattended use, save an API key directly into each named profile:

```sh
firemage login -s build --url https://build.example.com
firemage -s build apitoken create automation --expires-at "$(( $(date +%s) + 30 * 86400 ))" --save
firemage -s build whoami
```

`--save` requires an explicit profile selection and writes the generated key to
that profile's `apitoken` in the same `config.toml`, using mode 0600. It removes
only that profile's `authtoken` and `auth_token_path`, preserves the default
pointer and every other profile, and never prints the key. The old session file
stays on disk and its server session remains valid until expiry; this command
neither deletes nor revokes them. Without `--save`, creation still prints the
new token once as JSON for callers that supply `FIREMAGE_APITOKEN` themselves.

An API key inherits its owner's current permissions and works until expiration
or revocation. Creating it still obeys the server's `api_token_max_ttl`, default
365 days, and limit of 256 live API tokens per user. A key that mints another
cannot give it a later expiry than its own. Supplying both session and API token
inputs is an error.

`--scope provision` creates a key for provisioning tools such as a Terraform provider.
Besides `/v1/me` it reaches only manifest apply, preflight and bundles, secrets, identities,
the asset and kernel lists, host update status, check and install, host config and API
tokens; every other route answers 403. A key mints keys of its own scope or narrower, so a
`provision` key cannot mint a `full` one. Sessions and keys created without `--scope` are
`full`, and `apitoken list` shows each key's scope.

`POST /v1/apitokens/rotate`, called with an API key, replaces that key: the answer is a new
key with the same name and scope that lives as long as the old one did (creation to expiry,
capped by `api_token_max_ttl`), and the old key stops working in the same transaction. This is
how automation renews the key it runs with, since a key cannot mint one that outlives it.
Sessions are refused, and so are keys created before rotation existed. The trade-off: a leaked
key can be kept alive by rotating it until an administrator revokes it, but every rotation
invalidates the previous key, so a thief who rotates breaks the owner's copy and the theft shows
as a failing credential. `GET /v1/apitokens` marks the calling key with `"current": true`.

## Server profiles

One client configuration holds either a single server directly under `[client]`
or named servers under `[client.profiles.NAME]`. The existing single-server form
keeps working as the profile `default`:

```toml
[client]
url = "https://build.example.com"
auth_token_path = "/path/to/config.session.toml"
```

`firemage login -s lab --url https://lab.example.com` adds a second profile and
moves the existing settings into `[client.profiles.default]`. Its session stays
where it was. A first login to a non-default name writes the named form directly:

```toml
[client]
default = "build"

[client.profiles.build]
url = "https://build.example.com"
auth_token_path = "/path/to/config.session.build.toml"

[client.profiles.lab]
url = "https://lab.example.com"
auth_token_path = "/path/to/config.session.lab.toml"
```

The first login becomes the default. Later logins and `apitoken create --save`
leave that choice alone. Select a profile with `firemage -s build vm list`, or
set `FIREMAGE_SERVER=build`. Without a selection, commands use the pointer in
`[client] default`. Removing the default clears it. Without explicit connection
overrides, commands then require `-s` or `profile default NAME`; an empty profile
inventory needs a new login. Names are lowercase aliases of 1-63 letters, digits
or dashes, with a letter or digit at both ends, and cannot look like an ID.

| Command | Behavior |
| --- | --- |
| `profile list` | List profiles as JSON, with the default marked. |
| `profile show` | Show the resolved connection and session metadata as JSON, with overridden fields named; never print credentials. |
| `profile default NAME` | Choose the default explicitly. |
| `profile rename OLD NEW` | Rename a profile, carry its default pointer, and move a session at its derived path; keep a chosen session path. |
| `profile remove NAME` | Remove a profile and its derived session file; keep a chosen session file and report it on stderr. |

Profiles share no settings. Under `-s` or a nonempty `FIREMAGE_SERVER`, the URL,
socket, token, session path, CA and both API/OIDC proxy routes come from the
selected profile. Their environment variables are refused, even when empty.
Their flags are accepted only by a fresh `login`, which saves the change;
`--authtoken` and `--apitoken` are never accepted with a selection. Login
preferences `--username`, `--oidc` and `--password-stdin` keep their usual
flag, environment, then profile precedence. A login into the named default
without `-s` follows the same isolation rule.

Without a selection, other server commands preserve flag, environment, then
default-profile precedence. Only an empty `FIREMAGE_SERVER` means no selection;
empty token variables still count as explicit tokens. Local commands such as
`doctor`, `direct`, `serve`, offline manifest editing and profile mutations
reject a command-line `-s` and ignore `FIREMAGE_SERVER`. Profile management is
local and never contacts a server. See [Configuration](CONFIG.md#client-configuration)
for file placement and downgrade behavior.

### OIDC transport

OIDC device requests have separate local routing and destination trust. An empty
`client_oidc` table selects Direct. In the single form it is
`[client.client_oidc]`; in a named profile use
`[client.profiles.NAME.client_oidc]`. For example:

```toml
[client.client_oidc]
ca_cert = "/etc/firemage/identity-ca.pem"
[client.client_oidc.proxy]
url = "http://proxy.example.com:3128"
dns = "server"
username = "proxy-user"
password = { secret = "proxy-password" }
```

The same profile's `upstream_secrets` supplies the private local JSON credential
file for both explicitly selected local transports. The daemon's catalog and
credentials are never available before CLI login. API settings `upstream`, `ca_cert` and
`client_socket` do not configure identity-provider requests. An existing client
with an API proxy must select `client_oidc` explicitly before device login;
copy its proxy into that table to preserve the previous route. Direct can also
be selected with `--client-oidc ''`.

## Command groups

Use `firemage COMMAND --help` for the full option list. Resource names resolve to
owned catalog entries; ambiguous names require an ID. Revision-checked updates
use the revision returned by `get`.

| Group | Operations | Guide |
| --- | --- | --- |
| `profile` | `list`, `show`, `default NAME`, `rename OLD NEW`, `remove NAME` | [Server profiles](#server-profiles) |
| `user` | Bootstrap the first administrator offline; list, create, update and delete accounts as an administrator | [Configuration](CONFIG.md#authentication) |
| `apitoken` | List, create with `--expires-at UNIX`, optional `--scope provision` and `--save`, delete | [Authentication](#authentication) |
| `config` | `show`, `validate FILE --revision N`, `update FILE --revision N` | [Managed edits](CONFIG.md#managed-edits-and-oidc-routing) |
| `kernel` | List, get, upload, import, inspect `source`, alias, delete | [Kernels](KERNELS.md) |
| `asset` | List, get, upload, import, `git`, `refresh`, inspect/edit `source [--file]`, replace, download, alias, delete | [Assets](ASSETS.md) |
| `network` | Create, update, suggest addresses, inspect traffic, clear events | [Networks](NETWORKS.md) |
| `upstream-proxy` | Create/update from flags or `--file`, list, get, delete | [Egress](EGRESS.md#upstream-proxies) |
| `egress` | Create/update policies from flags or `--file`, list, get, delete, `unix-grants` | [Egress](EGRESS.md) |
| `secret` | `set`, `source NAME FILE [--revision N]`, `check`, `refresh`, list, delete | [Secrets](CREDENTIALS.md#secrets-and-providers) |
| `credential-provider` | Create/update with `--file`, list, get, delete | [Providers](CREDENTIALS.md#secrets-and-providers) |
| `identity`, `server-trust` | Managed keys, certificates, grants, trust, checks and activity | [Credentials](CREDENTIALS.md) |
| `mount` | Catalog, grants, VM attachments, remote `connect`, `status`, `issues`, `retry` | [Mounts](MOUNTS.md) |
| `service-map` | Catalog, export, status, events, export-events, clear-events | [Services](SERVICES.md) |
| `hardware` | Inventory, enrollment, VM grants, recording and events | [Hardware](HARDWARE.md) |
| `snapshot` | Library upload, download, trust, list, get and delete | [Snapshots](SNAPSHOTS.md) |
| `manifest` | Offline editing/validation/export and server apply | [Manifests](MANIFESTS.md) |
| `activity` | Recent management actions | |
| `host` | Host summary, `ca [OUT]`, administrator `image-cache` inspection/pruning | |

`kernel import`, `asset import`, `asset git` and `manifest add ... --download` accept
`--proxy ALIAS --dns server|proxy`. Omit `--proxy` for Direct; `--dns` requires
a proxy and overrides its destination DNS default. VM OCI flags use
`--image-proxy` and `--image-dns`. These settings control the server's download,
separately from the CLI's connection to Firemage. See
[connections and DNS](EGRESS.md#connections-and-dns).

HTTP rules can be written with `--rule`, TCP/Unix tunnels with `--tunnel`.
Use `--file POLICY.toml` for SOCKS rules and `--file PROXY.toml` for upstream
UDP capability. [Egress](EGRESS.md) contains the rule grammar and examples.

## VMs

`vm create` defines a VM from portable flags and imports it with names resolved from your catalog:

```sh
firemage vm create --name rust-build --kind job --description "Release builds" \
  --image docker.io/library/rust:1 --size-mib 8192 --vcpus 4 --memory 8192 \
  --kernel linux --network build-net --address 10.77.1.2 \
  --egress-policy registry-only --attach source:/opt/source.tar.gz --monitor metadata \
  --command '["/bin/sh", "/opt/build.sh"]' --userdata prepare.sh --replace
```

Omitted addresses and MAC are assigned automatically. `--userdata FILE` supplies
a script; `--userdata-asset ALIAS` references an asset. `--start --wait --exit-code`
creates and follows a run in one step. `--replace` updates a matching name.

`vm create --file` takes a raw spec with IDs; `vm import --file` takes a
portable document with aliases. `vm update ID SPEC.toml` takes
a raw spec. [VMs](VM.md) describes live changes, restart requirements and fields.

| Verb | Purpose |
| --- | --- |
| `list`, `get`, `delete [--delete-snapshots]` | Inventory |
| `start ID [--monitor off\|metadata\|pcap] [--userdata FILE] [--command JSON] [--env K=V] [--secret-env K=SECRET] [--vcpus] [--memory] [--metadata FILE] [--wait [--timeout S] [--exit-code]]` | Boot; Jobs take per-run overrides |
| `stop`, `pause`, `resume`, `shutdown`, `refresh` | Lifecycle |
| `rebuild ID [--image REF] [--size-mib N]`, `volume list ID`, `volume delete ID NAME` | Rebuild a stopped Persistent root or Job base; volume commands apply to Persistent VMs. See [Persistent VMs](VMS.md#volumes) and [Jobs](JOBS.md#refresh-the-base-image) |
| `wait ID [--timeout S] [--exit-code]` | Block until stopped |
| `logs ID [--stream serial\|firecracker] [--run] [--follow \| --segment N \| --full]` | Console and VMM logs; `--segment` reads one rotated `serial.log.N`, `--full` the whole history then the live file |
| `launch-plan ID`, `prepare`, `launch`, `metadata FILE`, `api METHOD PATH [--file BODY.toml]` | Low-level control |
| `run list\|get\|delete` | Job run history, see [Jobs](JOBS.md) |
| `file ls\|cp\|download ... [--run]` | Read files from a stopped disk or a finished run |
| `attachment list\|add ID ASSET /path\|remove ID /path` | Files handed to the guest, see [Assets](ASSETS.md) |
| `firemage mount attachments VM --file DOC.toml` | Replace synchronized mounts; this is a top-level mount command |
| `egress assign ID POLICY...\|clear\|status` | Replace ordered policy bindings, clear bindings or inspect effective routes |
| `snapshot save ID ALIAS\|restore ID SNAPSHOT\|export\|import` | Per-VM snapshots, see [Snapshots](SNAPSHOTS.md) |
| `network events\|summary\|export -o F\|pcap -o F\|clear --yes ... [--run]` | Recorded traffic, see [Monitoring](MONITORING.md) |
| `shell ID [NAME \| --session NAME] [--interrupt detach\|forward] [--detach-keys KEYS] [--user USER] [-- CMD ARGS...]` | Interactive terminal in a running VM, like `podman exec -it`; a NAME creates or attaches a named session |
| `session list ID`, `session kill ID NAME` | List (JSON, configured and added sessions included) or hang up named shell sessions |
| `session add ID NAME [--from SESSION] [--command JSON] [--arg ARG]... [--cwd DIR] [--user USER]`, `session delete ID NAME` | Add a named session copied from SESSION or the default shell, with overrides, or kill and remove an added one |
| `attach ID [--interrupt detach\|forward] [--detach-keys KEYS]` | Attach to the main process of a VM with `workload.tty`, like `podman attach` |

## Shells and workload attachment

Shells require server mode, administrator access and `web_terminal` on the VM.
Stdin must be a terminal. Redirected stdout contains raw PTY output, including
control sequences. Connections close when the caller's credential expires or is
revoked; a named session remains in the guest.

```sh
firemage vm shell builder                         # ephemeral shell
firemage vm shell builder work                   # create or reattach named shell
firemage vm shell builder --user developer -- /bin/bash -i
firemage vm session list builder
firemage vm session kill builder work
firemage vm session add builder codex-api --from codex --arg --search --cwd /work/api
firemage vm session delete builder codex-api
firemage vm attach builder                        # workload.tty main process
```

An ephemeral shell ends when disconnected. Named sessions and the main workload
survive detachment, network loss and server restart. Reattaching replays retained
output; a new attachment displaces the previous client. Existing named sessions
keep their original command and user. Configured names use the VM's session
settings and refuse command/user overrides.

| Input | Named session or main workload | Ephemeral shell |
| --- | --- | --- |
| Ctrl+C | Detach, print reattach command, exit 0 | Forward to the program |
| Ctrl+P, Ctrl+Q | Detach | End the connection |
| Ctrl+P, Ctrl+C | Forward Ctrl+C | Ordinary terminal input |
| `--interrupt forward` | Forward Ctrl+C instead of detaching | Default behavior |
| Ctrl+D | Forward to the program | Forward to the program |

`--detach-keys` accepts comma-separated characters or `ctrl-<key>`, up to eight.
An empty string disables that sequence. Combine `--interrupt forward` and
`--detach-keys ''` for unmodified input. Detach mode reserves Ctrl+C and a lone
Ctrl+P; a held Ctrl+P prefix expires after 300 ms.

A completed shell returns its remote exit code, or `128 + signal`. Connection,
authorization and protocol failures return 255. A detached named session returns
0; an external signal retains `128 + signal`. The CLI prints a reattach command
on connection loss and does not reconnect automatically.

`vm attach` requires `workload.tty = true` and uses reserved session `main`.
It waits for neither preparation nor userdata; use `vm logs --follow` while
those run. Stop the workload with `vm stop`, not `vm session kill main`.
Persistent VMs stay running after the main program exits. See
[Guest agent](GUEST_AGENT.md) for session settings, limits and guest requirements.

## IPv6 inputs

Network create/edit accepts `--subnet6`, `--gateway6` and `--host-address6`.
VM field input accepts `--address6`; provide both guest addresses for a
dual-stack network. `network suggest` returns every enabled family together.
Literal tunnel destinations use `NAME:LISTEN_PORT:[IPv6]:PORT`; unbracketed
IPv6 is rejected. Remote API URLs also need brackets around IPv6 literals.

## Hardware access

`hardware list` shows each access method's capability, enrolled devices and,
for administrators, current observations. `hardware discover` scans the
Bluetooth adapters in use until its deadline or Ctrl-C. Enrollment and new
or broader grants require an administrator; owners can revoke or narrow
existing grants.

```sh
firemage hardware enroll OBSERVATION_UUID --alias dev-phone
firemage hardware grant dev-phone --vm device-lab --access usbmuxd
firemage hardware grant serial-adapter --vm device-lab --access raw-usb
firemage hardware status --vm device-lab
firemage vm hardware env device-lab
firemage hardware recording --vm device-lab true
firemage hardware events --vm device-lab --limit 50
firemage hardware revoke dev-phone --vm device-lab
```

Access profiles are `raw-usb`, `usbmuxd`, and Bluetooth `observe` and `device`;
each must match the device's method. usbmuxd access permits device control and
pairing credential reads. Revocation closes connections but cannot erase
credentials already copied by the guest. Grants and recording changes apply
immediately. `vm hardware env` prints client settings; it does not change an
existing process environment.

`hardware get DEVICE`, `rename DEVICE ALIAS --revision N`, and
`delete DEVICE --revision N` accept an enrolled alias or UUID. A device with
active grants cannot be deleted. `events` also accepts `--device`, `--before`,
and `--run` with `--vm`.

Direct mode shares these commands while holding its data-directory lock. It can
enroll a durable usbmuxd UDID, raw USB `usb:VID:PID:SERIAL`, or paired Bluetooth
`ADAPTER_ADDRESS/DEVICE_ADDRESS` against a fresh observation within that
invocation. Temporary Bluetooth access requires server mode because separate
direct commands cannot maintain continuous observation. A foreground direct VM
holds the lock; live edits use server mode.

## Host doctor

```sh
sudo firemage -c /etc/firemage/config.toml doctor [--json] [--strict] [serve flags]
sudo firemage direct -d /var/lib/fm doctor [--json] [--strict]
```

`doctor` checks whether this host can run `serve` with the same flags, `FIREMAGE_*` variables and config file; `direct -d DIR doctor` (alias `check`) checks a data directory. Neither takes a lock, opens the database or calls the API, so both run next to a live server or VM. Run them as root with the service's environment, since its `PATH` decides which binaries `serve` finds.

The table goes to stdout; `--json` prints `version`, `source`, `data_dir`, `root`, `summary` and `checks` (`id`, `group`, `status`, `message`, `fix`) instead. Exit 0 means no failure, 1 a failure (or a warning with `--strict`), 2 a usage error. A failure means Firemage or the jailer would refuse; a warning is a risk. Messages carry paths, ids and addresses, never configuration values; a TOML error gives its line and column only. Side effects: a transient nftables table and nflog bind, a brief bind of a TCP listen address nothing answers on, and connections to configured hardware sockets as the hardware identity.

In direct mode, `vm start`, `vm create --start` and `apply` fail on a failing gate check for the VMs they run before touching state; `init`, the catalog verbs and `host` print the host-wide gate findings as warnings. Gate checks never probe versions.

| Check | Group | Direct gate | Requirement |
| --- | --- | --- | --- |
| `config` | config | | the file reads, parses and validates |
| `config-file` | config | | root-owned, private, protected parents (warning; server form only) |
| `root` | host | jailed | euid 0 |
| `kvm` | host | always | `/dev/kvm` readable and writable (warning with custom `firecracker_args`) |
| `tun` | host | networked | `/dev/net/tun` |
| `cgroup2` | host | jailed | cgroup v2 at `/sys/fs/cgroup`; the jailer parent, or the root, writable |
| `cgroup-controllers` | host | | `cpu`, `memory` and `pids` in the root `cgroup.controllers` (jailed) |
| `firemage-binary` | binaries | | this binary on a root-owned protected path (warning) |
| `firecracker` | binaries | always | executable on a root-owned protected path, named `firecracker` and statically linked for jailed VMs; `doctor` warns on releases other than 1.17.x |
| `jailer` | binaries | jailed | executable on a root-owned protected path; `doctor` warns when its version differs from Firecracker's |
| `jailer-range` | jailer | jailed | `jailer_uid_base` and `jailer_uid_count` overlap no passwd, group, subuid or subgid entry |
| `jailer-fsize` | jailer | jailed | each VM's `file_size_mib` leaves 64 MiB above `serial_max_bytes` (warning) |
| `data-dir` | paths | jailed | root-owned with protected ancestors; `doctor` warns when missing or relative |
| `kernel-dir`, `asset-dir`, `snapshot-dir` | paths | | root-owned with protected ancestors; a missing one only needs a protected parent (warnings) |
| `oci-cache` | paths | | OCI layer cache size within `oci_cache_max_bytes` (warning); skipped before the first pull |
| `sockets` | paths | always | the data directory is at most 81 bytes, so VM socket paths fit |
| `egress` | paths | egress | `egress/`, or its nearest existing parent, writable |
| `mkfs.ext4`, `debugfs` | tools | always | in `PATH` (warnings without Firemage-started VMs) |
| `ip`, `nft` | tools | networked | in `PATH` |
| `extraction` | tools | always | bubblewrap and `ldd` with `extraction_isolation = full` (warning) |
| `worker-sandbox` | tools | | `/usr/bin/bwrap` and `/usr/bin/ldd` when service maps, hardware or mounts are configured |
| `dbus-daemon` | tools | | `/usr/bin/dbus-daemon` when Bluetooth is configured |
| `net-admin` | network | networked | `CAP_NET_ADMIN` |
| `network-routing-lock` | network | managed NIC | protected root-owned namespace lock is accessible, or root can provision it; read-only check, see [Networks](NETWORKS.md#coordination-lock-and-upgrade) |
| `net-raw`, `nflog`, `nft-log-group` | network | networked | `CAP_NET_RAW`, an nflog bind, a netdev log rule; warnings unless a VM is monitored, see [Monitoring](MONITORING.md) |
| `trusted` | vmm | trusted | `allow_trusted_vms = true` |
| `local-roots` | vmm | local disks | `local_asset_roots` exist, root-owned for jailed VMs |
| `credential-workers` | tools | | reserved worker identity and root-owned OpenSSH agent executable, see [Managed credentials](CREDENTIALS.md) |
| `hardware-identity` | hardware | | `hardware.uid` and `gid` in `/etc/passwd` and `/etc/group` (warning unless Bluetooth is configured) |
| `raw-usb` | hardware | | sysfs and a root-owned `/dev/bus/usb` |
| `usbmuxd`, `bluetooth` | hardware | | socket identity, then a connection as the hardware identity; a missing socket warns, see [Hardware](HARDWARE.md) |
| `service-map-cgroup` | services | | the worker parent cgroup is ready, or worker setup can prepare it, see [Services](SERVICES.md) |
| `mount-roots` | mounts | | each granted root exists with its grant's owner (warning) |
| `listen` | listen | | Firemage already answers or the address binds (another service warns); a Unix socket's directory belongs to the service user |

## Upgrade

`firemage --config PATH migrate-outbound --dry-run` plans legacy outbound route
conversion while holding the data-directory lock. Omit `--dry-run` to back up and
apply it, or to resume an interrupted apply. Supply the same server flags and
environment as startup. See [configuration migration](CONFIG.md#migrating-legacy-outbound-routes)
for cutover and rollback instructions.
