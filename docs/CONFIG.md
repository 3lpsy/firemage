# Server configuration

How `firemage serve` is configured: one TOML file with `[server]` and `[client]` tables, overridable by environment variables and command-line options.

Precedence is option, then environment variable, then TOML, then default. `-c PATH` or `FIREMAGE_CONFIG` selects the file; the default is `$XDG_CONFIG_HOME/firemage/config.toml` (or `~/.config/firemage/config.toml`). A starting point is [config.toml.example](config.toml.example). The `[client]` half is covered in [CLI](CLI.md); direct mode derives most of these from its data directory, see [Direct mode](DIRECT.md).

Every `[server]` key below is also `--<key-with-dashes>` on `serve` and `FIREMAGE_<KEY>` in the environment. Settings marked "restart" are read once at start; the rest of the file can also be edited live through `firemage config update`, which applies without a restart and refuses the host settings.

## Listener and TLS

| Key | Default | Notes |
| --- | --- | --- |
| `listen` | `127.0.0.1:8080` | Plain HTTP only on loopback; any other address needs `tls_cert` and `tls_key`. Restart. |
| `tls_cert`, `tls_key` | none | PEM certificate chain and private key for native HTTPS. Restart. |
| `unix_socket` | none | Serve on a Unix socket instead of TCP; the parent directory must exist. Restart. |
| `unix_socket_mode` | `0600` | `0660` shares the socket with `unix_socket_gid`. Restart. |
| `unix_socket_gid` | none | Numeric group allowed to connect when the mode is `0660`. Restart. |
| `public_url` | `http://127.0.0.1:8080` | The URL browsers and OIDC redirects use; set it behind a reverse proxy. |
| `webui_dir` | embedded | Serve the web UI from a directory instead of the embedded build. |

A server listens on TCP or on the socket, not both. Behind a reverse proxy, keep `listen` on loopback and give the proxy generous timeouts: asset preparation and VM start can take minutes.

## Storage

| Key | Default | Notes |
| --- | --- | --- |
| `data_dir` | `data` | Databases, VM directories, run disks, egress state; at most 81 bytes so VM socket paths fit, 49 when trusted VMs use the [web shell](GUEST_AGENT.md#web-shell). Restart. |
| `database` | SQLite in `data_dir` | A SQLite URL such as `sqlite:///var/lib/firemage/firemage.db?mode=rwc`. Restart. |
| `kernel_dir` | `/var/lib/firemage/kernels` | Kernel catalog; files placed here are picked up by name, see [Kernels](KERNELS.md). |
| `asset_dir` | `/var/lib/firemage/assets/files` | Uploaded file assets, see [Assets](ASSETS.md). |
| `asset_max_bytes` | 1 GiB | Largest upload, and the size cap of guest outputs. Restart. |
| `snapshot_dir` | `data_dir/snapshots` | Snapshot library, see [Snapshots](SNAPSHOTS.md). |
| `snapshot_max_bytes` | 64 GiB | Largest snapshot archive, compressed or expanded. |
| `local_asset_roots` | none | Directories a VM may reference as local disk images; at most 64 absolute paths, root-owned when jailed. |
| `external_socket_roots` | none | Directories where external VMs may expose their Firecracker socket. |
| `firemage_guest_bin_path` | embedded | Override the static guest helper injected into VMs, see [Guest agent](GUEST_AGENT.md). |

## Authentication

| Key | Default | Notes |
| --- | --- | --- |
| `session_ttl` | 86400 | Browser and CLI session lifetime in seconds, 60 to 2592000. |
| `oidc_issuer`, `oidc_client_id` | none | Set together to enable OIDC device login and browser sign-in. |
| `oidc_client_secret` | none | Supply through `FIREMAGE_OIDC_CLIENT_SECRET` rather than the file. |
| `oidc_ca_cert` | system trust | PEM CA for a private identity provider. |

The first administrator is created offline with `firemage -c CONFIG user bootstrap NAME` before the server starts; local passwords are 12 to 1024 bytes. API tokens are created by users and carry their owner's permissions, including administrator ones, so treat a token like the account. See [CLI](CLI.md) for login and tokens.

## Isolation

| Key | Default | Notes |
| --- | --- | --- |
| `firecracker` | `firecracker` on PATH | The VMM binary. Jailed VMs need it on a root-owned path named `firecracker`. Restart. |
| `firecracker_args` | none | Extra arguments for every VMM (TOML array; comma separated in the environment). `--api-sock` and `--no-api` are reserved. |
| `jailer` | `jailer` on PATH | The Firecracker jailer, see [Jailer](JAILER.md). Restart. |
| `jailer_uid_base`, `jailer_uid_count` | none | A reserved host UID/GID range, base at least 65536, set together; each jailed VM takes one id. Restart. |
| `jailer_cgroup_parent` | none | cgroup v2 parent for jailed VMs. Restart. |
| `allow_trusted_vms` | `false` | Permit `security.mode = "trusted"` VMs, which run the VMM unjailed. |
| `allow_external_vms` | `false` | Permit VMs whose VMM is managed outside Firemage through a socket. |
| `allow_unrestricted_raw_api` | `false` | Permit every operation on `vm api`, the raw Firecracker passthrough. |
| `extraction_isolation` | `full` | Sandbox around `debugfs` for exit codes, outputs and `vm file`: `full` is bubblewrap namespaces plus a seccomp filter, `namespaces` drops the filter, `none` runs the host `debugfs` directly. Anything but `full` is a preflight warning and is logged on every read. Restart. |

Jailed is the default and needs root, the jailer, cgroup v2 and the UID range. Without a range, only trusted VMs can run, and only when allowed. Every mode reads guest disks through bubblewrap unless `extraction_isolation = "none"`.

## Networking

| Key | Default | Notes |
| --- | --- | --- |
| `egress_upstream` | none | Server-wide upstream proxy for guest egress, as inline TOML proxy fields, see [Egress](EGRESS.md). Restart. |
| `network_max_rows` | 256000 | Monitoring rows kept per run or Persistent VM; only totals continue past it. 1000 to 10000000. |
| `network_pcap_max_bytes` | 256 MiB | Packet capture ring per run or VM, 1 MiB to 64 GiB. |
| `network_pcap_full` | `false` | Keep whole frames in captures instead of the first 128 bytes. |

Guest networks, their policies and the requirements on the host (`ip`, `nft`, `/dev/net/tun`) are described in [Networks](NETWORKS.md); capture in [Monitoring](MONITORING.md).

## Example

```toml
[server]
listen = "127.0.0.1:8080"
public_url = "https://build.example.com"
data_dir = "/var/lib/firemage"
jailer_uid_base = 100000
jailer_uid_count = 10000
jailer_cgroup_parent = "firemage"
network_pcap_max_bytes = 1073741824
# Every guest that needs the internet leaves through the corporate proxy.
egress_upstream = { url = "http://proxy.example.com:3128" }

[client]
url = "https://build.example.com"
```
