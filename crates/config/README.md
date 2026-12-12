Server and client TOML settings, validation and managed edits.

- [cli-config](../cli-config) parses flags and environment values. The caller merges those overrides with file settings before applying defaults.
- Server edits use revision checks, redact private values, and report restart requirements.
- Session TTL applies live; it is a CLI session's lifetime and a browser session's idle timeout. `session_max_lifetime` (30 days default, 60 s to 365 days) caps a browser session however active; it requires a restart. Other editable fields save for restart; `ConfigView.fields` classifies every field as Editable or Locked, with units, sensitivity and restart state. Stored values are validated even when environment or CLI overrides mask them.
- Executables, host paths, identity ranges and privilege permissions are deployment-owned; API edits cannot change them.
- Unix listeners default to `0600`; shared access requires explicit `0660` and a numeric group ID.
- `network_max_rows`, `network_pcap_max_bytes` and `network_pcap_full` bound network monitoring; all three require a restart and `direct init` accepts them.
- `serial_max_bytes` (32 MiB default, 1 MiB to 64 GiB) is the size at which a VM's `serial.log` rotates into a numbered segment; it requires a restart.
- `serial_max_segments` (8 default, 1 to 1024) is how many rotated segments a run or Persistent VM keeps; it requires a restart.
- `oci_cache_max_bytes` (32 GiB default, 0 to 16 TiB) caps the shared OCI layer cache in `data_dir/oci-cache`; 0 keeps nothing between pulls. It requires a restart.
- `extraction_isolation` (`full`, `namespaces`, `none`) selects the sandbox around guest disk reads; it is a host setting the API refuses to edit. `[client]` settings live in `client.rs`.
- `write_private` writes a uniquely named `<name>.*.tmp` (0600) next to the target and renames it into place, so a crash mid-write never blocks a later write.
- `mount_policy` is deployment-owned: allowed roots, storage prefixes, metadata profiles, worker identities and resource limits. Remote clients can select an upstream proxy and a private local credential file.

- `service_map_policy` is editable for restart and disabled by default: bind address/port/owner grants, worker identities, cgroup limits, TLS verification exceptions and optional diagnostic client addresses. `Server::service_map_policy()` derives the worker cgroup parent `<jailer_cgroup_parent>-services` when a cgroup is required and none is set.
- `unix_tunnel_grants` is a host-only list of exact socket paths, owner UUIDs and client/peer identities. Empty by default; changes require restart and are rejected by managed API edits.
- `hardware` is optional host-only raw USB, usbmuxd and BlueZ configuration with non-root credentials. Sockets default to the standard paths; an omitted `peer_uid` is discovered and omitted `adapters` means every BlueZ adapter. `Server::reserved_peers()` lists the identities discovery refuses (service-map worker, jailer range). The older `usbip` and `usb` table names load as aliases; saves write `raw_usb` and `usbmuxd`. Backend changes require restart.

- `oidc_outbound` binds an explicit connection to a stable proxy owner ID. Direct has no owner. The runtime checks owner status, proxy revision and secret dependencies for each login request.
- `[client.client_oidc]` configures the CLI device flow separately from the API connection. An empty table selects Direct with system trust. `proxy` and `ca_cert` opt into local proxy and destination trust; `upstream_secrets` supplies local credentials. Existing API-proxied device flows require an explicit choice before login.
