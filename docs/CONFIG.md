# Server configuration

How `firemage serve` is configured: one TOML file with `[server]` and `[client]` tables, overridable by environment variables and command-line options.

Precedence is option, then environment variable, then TOML, then default. `-c PATH` or `FIREMAGE_CONFIG` selects the file; the default is `$XDG_CONFIG_HOME/firemage/config.toml` (or `~/.config/firemage/config.toml`). A starting point is [config.toml.example](config.toml.example). The `[client]` half is covered in [CLI](CLI.md); direct mode derives most of these from its data directory, see [Direct mode](DIRECT.md).

`firemage doctor` takes the same file, options and variables and checks them against this host before a start, see [CLI](CLI.md#host-doctor).

Runtime `[server]` settings also have `--key-with-dashes` options on `serve`
and `FIREMAGE_KEY` environment variables. Nested policies use TOML values;
`outbound_configuration_version` is written by migration and has no override.

`firemage config update` saves Editable fields and refuses Locked host settings.
Only `session_ttl` applies immediately; other changes require a daemon restart.
Responses show active and pending settings, overrides and changed fields. CLI
and environment overrides remain authoritative.

## Signed updates

Administrators use **Host → Check for updates** to view a newer stable release
and its notes. Checking works while VMs run; **Update** requires every VM stopped.
Installation verifies the signed manifest and binary digest, blocks new lifecycle
work, replaces the executable and restarts the server. Missing notes do not block
installation. The Host page keeps the last update result available after reconnecting.

Configure the source in `[server.updater]` or supply the block as TOML through
`FIREMAGE_UPDATER`. Changes require a restart.

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | Enables manual checks and installation. |
| `manifest_url` | `https://github.com/3lpsy/firemage/releases/latest/download/update.json` | Signed stable-release metadata. Its signature is the sibling `update.json.sig`. |
| `artifact_url_template` | `https://github.com/3lpsy/firemage/releases/download/v{version}/{artifact}` | Binary and `CHANGELOG.md` URLs; only `{version}` and `{artifact}` placeholders are accepted. |
| `releases_url` | `https://github.com/3lpsy/firemage/releases` | Link shown when release notes cannot be loaded. |
| `public_key` | Embedded release key | Host-only Ed25519 public-key PEM or base64 raw 32-byte key. Never editable through the API. |
| `outbound` | Direct | Uses the same `owner` and `connection` fields as OIDC routing below. |

All update URLs and redirects require HTTPS. Private destinations and proxy DNS
use the existing host grants. The updater does not inherit environment HTTP
proxies. A custom signing key must be set in the host configuration or environment;
the settings page displays its fingerprint.

Newly mirrored releases also provide stable installer asset names beneath
`releases/latest/download/`: `firemage-linux-x86_64`,
`firemage-guest-linux-x86_64` and `firemage-hardware-kernel-linux-x86_64`, each
with a matching `.sha256` file. Older mirrored releases may lack these aliases.
Verify installer downloads against signed `update.json`; the updater continues
to use its immutable versioned artifact names.

The first updater-capable binary must be installed manually. Automatic replacement
requires a supported writable Linux x86-64 executable and embedded guest helper/web UI.
An external helper or web UI requires a manual upgrade.

If startup fails after replacement, stop the daemon and inspect
`data_dir/server-update.json`. Once its phase reaches `migrating`, do not run the
previous binary against the current database. Preserve the failed database and
its `-wal`/`-shm` files, then restore the journal's `backup` database and `previous`
executable together. Move the preserved journal aside before restarting the
restored version. Keep the recovery files until the server is healthy; the backup
folder's `config.toml` is a server-settings snapshot, not a replacement for the
full configuration file.

## Listener and TLS

| Key | Default | Notes |
| --- | --- | --- |
| `listen` | `127.0.0.1:9876` | Plain HTTP only on loopback; any other address needs `tls_cert` and `tls_key`. Restart. |
| `tls_cert`, `tls_key` | none | PEM certificate chain and private key for native HTTPS. Restart. |
| `unix_socket` | none | Serve on a Unix socket instead of TCP; the parent directory must exist. Restart. |
| `unix_socket_mode` | `0600` | `0660` shares the socket with `unix_socket_gid`. Restart. |
| `unix_socket_gid` | none | Numeric group allowed to connect when the mode is `0660`. Restart. |
| `public_url` | `http://127.0.0.1:9876` | The URL browsers and OIDC redirects use; set it behind a reverse proxy. |
| `webui_dir` | embedded | Serve the web UI from a directory instead of the embedded build. |

A server listens on TCP or on the socket, not both. Behind a reverse proxy, keep `listen` on loopback and give the proxy generous timeouts: asset preparation and VM start can take minutes.

## Storage

| Key | Default | Notes |
| --- | --- | --- |
| `data_dir` | `data` | Databases, VM directories, run disks, egress state and the OCI layer cache (`oci-cache/`); at most 81 bytes so VM socket paths fit. Restart. |
| `database` | SQLite in `data_dir` | A SQLite URL such as `sqlite:///var/lib/firemage/firemage.db?mode=rwc`. Restart. |
| `kernel_dir` | `/var/lib/firemage/kernels` | Kernel catalog; files placed here are picked up by name, see [Kernels](KERNELS.md). |
| `asset_dir` | `/var/lib/firemage/assets/files` | Uploaded file assets, see [Assets](ASSETS.md). |
| `asset_max_bytes` | 1 GiB | Largest upload, and the size cap of guest outputs. Restart. |
| `snapshot_dir` | `data_dir/snapshots` | Snapshot library, see [Snapshots](SNAPSHOTS.md). |
| `snapshot_max_bytes` | 64 GiB | Largest snapshot archive, compressed or expanded. |
| `serial_max_bytes` | 32 MiB | Size at which a VM's `serial.log` rotates into the next numbered segment (`serial.log.1`, `serial.log.2`, ...); segments are kept until the run or VM is deleted. 1 MiB to 64 GiB. Restart. |
| `oci_cache_max_bytes` | 32 GiB | Compressed OCI layers, configs and manifests kept between pulls, so a repeated pull downloads only what changed. Pruned least recently used after each pull; size it above your largest image. 0 keeps nothing. At most 16 TiB. Restart. |
| `mount_policy` | disabled | Host grants and worker limits for synchronized directories and object storage. See [Mounts](MOUNTS.md#host-configuration). |
| `local_asset_roots` | none | Directories a VM may reference as local disk images; at most 64 absolute paths, root-owned when jailed. |
| `external_socket_roots` | none | Directories where external VMs may expose their Firecracker socket. |
| `firemage_guest_bin_path` | embedded | Override the static guest helper injected into VMs, see [Guest agent](GUEST_AGENT.md). |

## Authentication

| Key | Default | Notes |
| --- | --- | --- |
| `session_ttl` | 86400 | Browser and CLI session lifetime in seconds, 60 to 2592000. |
| `api_token_max_ttl` | 31536000 | Longest API token lifetime in seconds, 60 to 315360000. |
| `oidc_issuer`, `oidc_client_id` | none | Set together to enable OIDC device login and browser sign-in. |
| `oidc_client_secret` | none | Supply through `FIREMAGE_OIDC_CLIENT_SECRET` rather than the file. |
| `oidc_ca_cert` | system trust | PEM CA for a private identity provider. |

The first administrator is created offline with `firemage -c CONFIG user bootstrap NAME` before the server starts; local passwords are 12 to 1024 bytes. API tokens are created by users and carry their owner's permissions, including administrator ones, so treat a token like the account. See [CLI](CLI.md) for login and tokens.

Deleting a user requires removing its owned resources first and also deletes
its credential activity history. Other users' history is retained.

## Managed edits and OIDC routing

`GET /v1/config` classifies every server field as Editable or Locked. Editable
fields include the OIDC issuer, client ID, secret and outbound connection,
public URL, token lifetimes, catalog/cache/capture limits, service-map policy
and log format. The OIDC CA file is Locked.
Executables, paths, listener/TLS files, isolation and host grants remain Locked.
The Configuration Editor shares one draft between its forms and TOML view.
The API validates stored values even when an environment override masks them,
requires the current revision and writes the file atomically with private
permissions. Saving never restarts the daemon or moves data. Keep `<redacted>`
to retain an existing secret, supply a new value to replace it, or omit the
secret field to clear it. The client table remains outside server management.

Server OIDC can select Direct explicitly:

```toml
[server.oidc_outbound.connection.route]
mode = "direct"
```

A catalog proxy requires its stable owner ID and proxy ID:

```toml
[server.oidc_outbound]
owner = "11111111-1111-4111-8111-111111111111"
[server.oidc_outbound.connection]
dns = "server"
[server.oidc_outbound.connection.route]
mode = "proxy"
proxy = "22222222-2222-4222-8222-222222222222"
```

The owner must remain enabled. Proxy deletion, dependency changes and failures
stop affected login requests without changing their route. New API selections
must belong to the editing administrator; retaining an existing owner's binding
does not reassign it. Local password login remains available for recovery.
Discovery, token exchange and JWKS use this connection. The browser's own
navigation and CLI device requests use their respective local connections.
`oidc_ca_cert` trusts the destination only; the selected proxy has its own CA.
With Server DNS, private identity providers need a matching
`outbound_private_hosts` entry. Proxy DNS instead requires an authorized
destination-name delegation.

For destination DNS delegation, see [Outbound access](#outbound-access).

New configurations default omitted `oidc_outbound` to Direct. The migration
command preserves active legacy OIDC's global proxy and configured owner. If
that proxy has no owner, supply `--outbound-proxy-owner` to the migration command
or configure an explicit OIDC connection. Proxy DNS migration grants the issuer
host; add grants for any different hosts returned by OIDC discovery.

## Isolation

| Key | Default | Notes |
| --- | --- | --- |
| `firecracker` | `firecracker` on PATH | The VMM binary. Jailed VMs need a statically linked build (the official release) on a root-owned path named `firecracker`. Restart. |
| `firecracker_args` | none | Extra arguments for every VMM (TOML array; comma separated in the environment). `--api-sock` and `--no-api` are reserved. |
| `jailer` | `jailer` on PATH | The Firecracker jailer, see [Jailer](JAILER.md). Restart. |
| `jailer_uid_base`, `jailer_uid_count` | none | A reserved host UID/GID range, base at least 65536, set together; each jailed VM takes one id. Restart. |
| `jailer_cgroup_parent` | `firemage` | cgroup v2 parent for jailed VMs. Restart. |
| `allow_trusted_vms` | `false` | Permit `security.mode = "trusted"` VMs, which run the VMM unjailed. |
| `allow_external_vms` | `false` | Permit VMs whose VMM is managed outside Firemage through a socket. |
| `allow_unrestricted_raw_api` | `false` | Permit every operation on `vm api`, the raw Firecracker passthrough. |
| `extraction_isolation` | `full` | Sandbox around `debugfs` for exit codes, outputs and `vm file`: `full` is bubblewrap namespaces plus a seccomp filter, `namespaces` drops the filter, `none` runs the host `debugfs` directly. Anything but `full` is a preflight warning and is logged on every read. Restart. |

Jailed is the default and needs root, the jailer, cgroup v2 and the UID range. Without a range, only trusted VMs can run, and only when allowed. Every mode reads guest disks through bubblewrap unless `extraction_isolation = "none"`.

## Credential workers

`credential_workers` reserves a non-root `uid` and `gid` for host-managed key workers when the server runs as root. Both values must be supplied together. `max_workers_per_vm` defaults to 8 and accepts 1 to 32. Restart after changing these settings. See [Managed credentials](CREDENTIALS.md) for isolation, guest requirements and server trust.

## Networking

| Key | Default | Notes |
| --- | --- | --- |
| `network_route_table` | `61822` | Numeric routing table containing exact managed guest routes. Excludes 0, 253, 254 and 255. Stop managed VMs before changing; restart. |
| `network_rule_priority` | `100` | Selector-free IPv4/IPv6 rule priority, 1–32765. Foreign collisions fail with a diagnostic; stop managed VMs before changing, then restart. |
| `unix_tunnel_grants` | empty | Exact named Unix socket grants with explicit owner UUIDs and client/peer identities. Host-only; restart required. See [Unix tunnels](EGRESS.md#host-unix-sockets). |
| `outbound_private_hosts` | none | Host names, IPs or `*` globs that remote disk, OCI registry, kernel and asset downloads may reach on private or explicitly allowed loopback addresses; other destinations must be public. Entries take no port and no trailing dot. An IP entry matches only URLs that use that literal IP. `*.example.internal` matches names under that domain but not `example.internal`, and a glob's last label must be literal. A glob trusts every name in that zone except for loopback, link-local and the host's own addresses. Link-local and metadata destinations remain blocked; IMDS requires an authorized metadata profile. Every remote resource selects its own connection and DNS. Proxy DNS also requires an owner/proxy/hostname delegation. Restart. |
| `service_map_policy` | disabled | Host grants for inbound listeners, worker isolation and resource ceilings. Workers use the `<jailer_cgroup_parent>-services` cgroup unless `worker_limits.cgroup_parent` is set. See [Services](SERVICES.md) for server and direct configuration. Restart. |
| `network_max_rows` | 256000 | Monitoring rows kept per run or Persistent VM; only totals continue past it. 1000 to 10000000. |
| `network_pcap_max_bytes` | 256 MiB | Packet capture ring per run or VM, 1 MiB to 64 GiB. |
| `network_pcap_full` | `false` | Keep whole frames in captures instead of the first 128 bytes. |

Outbound TLS trusts public roots and the host certificate store. Set
`SSL_CERT_FILE` or `SSL_CERT_DIR` on the Firemage process to supply private host
trust, including for HTTPS kernel and asset downloads. These variables affect
all destinations and HTTPS proxies in that process. An unreadable or empty
explicit trust source rejects connections. A CA configured on one proxy or
resource remains limited to that peer's TLS handshake.

The routing tuple also persists in direct configuration. Guest destinations use
this table; outbound proxy connections and every other destination follow the
host's ordinary policy rules. See [Networks](NETWORKS.md#coordination-lock-and-upgrade)
for protected lock provisioning and upgrade guidance.

Guest networks, their policies and the requirements on the host (`ip`, `nft`, `/dev/net/tun`) are described in [Networks](NETWORKS.md); capture in [Monitoring](MONITORING.md).

## Outbound access

Every outbound resource selects Direct or an owned proxy. There is no shared
fallback proxy. The selected connection also controls destination DNS; see
[connections and DNS](EGRESS.md#connections-and-dns). Proxy TLS trust and
destination TLS trust are separate.

| Host setting | Purpose |
| --- | --- |
| `outbound_private_hosts` | Authorize private destinations for resource downloads and supported host clients; see the Networking table |
| `outbound_dns_delegations` | Permit an owner and proxy to resolve listed destination hostnames |
| `socks_udp_relay_grants` | Permit a SOCKS5 upstream to advertise a UDP relay outside its verified TCP peer |

These settings are Locked in the Configuration Editor and require a daemon
restart. Choosing Proxy DNS in a resource or adding a proxy to the catalog does
not create a host grant. Server DNS resolves and pins approved addresses locally;
Proxy DNS delegates that decision and cannot enforce local destination CIDRs.

```toml
[[server.outbound_dns_delegations]]
owner = "11111111-1111-4111-8111-111111111111"
proxy = "22222222-2222-4222-8222-222222222222"
hosts = ["identity.example.com"]

[[server.outbound_dns_delegations]]
owner_username = "admin"
proxy_alias = "gateway"
hosts = ["git.example.com", "storage.example.com"]

[[server.socks_udp_relay_grants]]
owner = "11111111-1111-4111-8111-111111111111"
proxy = "22222222-2222-4222-8222-222222222222"
relays = ["192.0.2.20/32"]
```

Each grant names its owner with `owner` (a lowercase UUID) or `owner_username`,
and its proxy with `proxy` (a lowercase UUID) or `proxy_alias`, exactly one of
each. Names match byte for byte, so `ADMIN` does not match `admin`. Firemage
resolves them at each use, never at start: a grant may name a proxy before it
exists and applies once the owner creates it, without a restart.

A name grant follows renames. Renaming the proxy drops its grants and updates
its running VMs' egress; another proxy of the same owner that takes the alias
gains them. Renaming a user moves its username grants; running VMs see that at
their next start or a daemon restart. Use the UUID form for a binding that must
not move. Without a separate UDP relay
grant, only the verified TCP control peer is accepted. UDP also requires
`udp = {}` on the SOCKS5 proxy. See [SOCKS5 endpoints](EGRESS.md#socks5-endpoints)
for guest listener activation and limits.

## Logging

| Key | Default | Notes |
| --- | --- | --- |
| `log_path` | none | Also append logs to this file. Absolute, with an existing parent; created `0600`, never opened through a symlink, and refused when another user owns it or it has other hard links. Host-managed. Restart. |
| `log_format` | `text` | `text`, or `json` for one object per line. Applies to the file; stderr is always text. Restart. |

`serve` logs at `info`: startup, listeners, state changes, and failures with their cause. Other commands print warnings and errors only. Under systemd every line carries its priority, so `journalctl -u firemage -p warning` shows only problems.

`RUST_LOG` changes the level and refines these defaults rather than replacing them. `RUST_LOG=debug` adds per-request and per-attempt detail, `RUST_LOG=firemage_runtime=debug` limits it to one crate, and `RUST_LOG=debug,reqwest=debug` opts a quiet dependency back in. Dependencies that would log signed requests, terminal traffic or SQL values stay at `warn` whatever `RUST_LOG` says. An invalid `RUST_LOG` is reported and ignored.

Sandboxed workers write to their parent, which logs each line under `firemage::worker` with the worker kind and its mount id or generation. A worker that dies logs `worker exited` with its exit status and last lines.

Logs never carry secret values, tokens, environment values or request bodies; URLs keep their host and query keys only.

Firemage does not rotate the file. It notices a rename at its next write and reopens the path, so logrotate needs no `copytruncate`:

```
/var/log/firemage/firemage.log {
    weekly
    rotate 8
    compress
    delaycompress
    create 0600 root root
}
```

## Example

```toml
[server]
listen = "127.0.0.1:9876"
public_url = "https://build.example.com"
data_dir = "/var/lib/firemage"
jailer_uid_base = 100000
jailer_uid_count = 10000
jailer_cgroup_parent = "firemage"
network_pcap_max_bytes = 1073741824

[client]
url = "https://build.example.com"
```

## IPv6 endpoints

`server.listen = "[::1]:9876"` serves IPv6 loopback. An explicit `[::]:PORT`
management listener serves IPv4 and IPv6 independent of the host's
`bindv6only` default, and requires the existing public-listener TLS setup.
Concrete IPv6 management addresses, service listeners and egress frontends
are IPv6-only. Mapped IPv4 endpoints are normalized before loopback and bind
checks. Remote URLs use bracketed literals, such as `https://[2001:db8::10]:8443`.

Network definitions use optional `subnet6`/`gateway6` pairs and VM attachments
use `address6`. See [Networks](NETWORKS.md); environment changes still require
a restart. Native MMDS needs an IPv4 address, so metadata users should choose
dual-stack rather than IPv6-only.

## Optional host hardware backends

`server.hardware` enables exact-device raw USB, usbmuxd and BlueZ forwarding.
It takes explicit non-root `uid`/`gid`, an optional `raw_usb` table, and optional
`usbmuxd` and `bluetooth` endpoint tables. Their sockets default to the standard
paths, an omitted `peer_uid` is discovered from the socket owner, and omitted
Bluetooth `adapters` means every BlueZ adapter. The older `usbip` and `usb` names still work.
These host-only settings require a daemon restart and cannot be changed through
managed config PUT or VM imports. Direct initialization persists them in its
private configuration. Device grants and recording have separate live controls.
See [Hardware](HARDWARE.md) for prerequisites, access profiles and guest client
settings.

## Secrets and providers

Stored Secrets, Vault sources and AWS providers are catalog resources, not
server configuration values. See [Credentials](CREDENTIALS.md#secrets-and-providers)
for creation, routes, caching and rotation. Host EC2 profiles live under
`mount_policy.metadata_profiles`; [Mounts](MOUNTS.md#object-storage-and-credentials)
shows the required owner grants and connection.

### Migrating legacy outbound routes

Stop every VM normally before stopping the daemon and any `firemage direct`
process. A daemon restart can preserve VMMs, but migration refuses running or
paused VMs. Use the same
configuration path and server environment/flags as normal startup so the planner
captures the effective legacy proxy. First inspect the redacted plan:

```sh
firemage --config /path/to/config.toml migrate-outbound --dry-run
firemage --config /path/to/config.toml migrate-outbound
```

The dry run lists each changed route and destination DNS choice, with credential
values and proxy URLs omitted. It uses a disposable database copy. Applying creates private database
and configuration backups in `outbound-migration-backup` under the data directory,
then writes a private `outbound-migration-v1.json` journal. The journal includes
configuration values and must remain private. Repeating the apply command resumes
an interrupted migration with the same proxy IDs. Startup refuses an unfinished
journal or legacy stored routes.

Migration preserves explicit Direct routes, imports legacy proxies into each
resource owner's catalog, records destination DNS, and replaces inherited routes
in policies, VM sources, S3 mounts and SSH trust definitions. OIDC retains its
previous global proxy route when enabled, unless already configured explicitly.
A resource cannot inherit another owner's proxy Secret references; assign an owned
proxy first.
Downloaded catalog files keep their existing bytes without invented source data.
Locally captured snapshots retain their archive bytes and catalog identity. Their
migrated policy views live in the private journal and remain usable after deleting
the source VM. Uploaded snapshots with inherited routes need the source host's
migration input; Firemage does not assume this host's old default was their route.

The output configuration includes `outbound_configuration_version = 1`. Remove
legacy `FIREMAGE_EGRESS_UPSTREAM` and `FIREMAGE_OUTBOUND_PROXY_OWNER` overrides before
restarting. Later configuration edits remain supported. For CLI device login,
choose `client.client_oidc` explicitly when the API client has a proxy; copy its
proxy into that field to retain the former shared route.

To roll back, stop all Firemage processes and restore the matching pre-migration
database and configuration together, using the previous binary. Preserve the new
database, journal and backups separately before restoring. Do not run an older
binary against the migrated database.
