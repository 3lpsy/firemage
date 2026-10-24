# Services

Service maps publish a VM's TCP or UDP port on the Firemage host. They are
opt-in: the host must grant the bind address, port and listener mode, and a VM
must attach a route. The Services page lists maps, targets, listener status and
certificate expiry. VM create/edit can attach routes or create a map. A running
managed VM with an existing network interface can add, replace or remove routes
without restarting. Its first service attachment needs no guest helper update.
Removed targets lose open TCP, WebSocket and UDP connections before the change
is reported as applied; unchanged targets keep their connections.

A map owns one listener and one or more routes. Raw TCP and UDP have one route.
HTTP routes match exact hostnames; TLS passthrough routes use the visible SNI
hostname. A route targets one VM at a time. A stopped target waits without
starting a VM. A job route uses its current running attempt; it never falls
back to a finished attempt. Stopping the target closes its active connections.

## Address families

A listener binds one IPv4 or IPv6 host address. IPv6 service sockets are
explicitly IPv6-only; they do not consume IPv4 host grants. Either frontend
family can reach either guest family for TCP, UDP, HTTP, TLS and WebSockets.
Backend TLS names and trust remain separate from the selected guest address.

A route's optional `guest_family` is `auto`, `ipv4` or `ipv6`. Automatic uses
IPv4 when the VM has it, otherwise IPv6. Select IPv6 explicitly when an
application on a dual-stack VM listens only on IPv6. Attaching or editing a
route fails if the VM lacks the requested family. Route and binding changes
apply live and revoke connections that used the old target.

## Host authorization

Services are disabled by default. Add grants to the server configuration or
the direct data directory's `firemage.toml`. This example permits local TCP
and HTTP listeners on ports 8080 through 8090:

```toml
[server.service_map_policy]
enabled = true
worker_uid = 65534
worker_gid = 65534

[[server.service_map_policy.grants]]
addresses = ["127.0.0.1/32"]
ports = [{ first = 8080, last = 8090 }]
modes = ["tcp", "http"]
```

Use a dedicated non-root worker identity for a privileged server. Each map has
one worker, bounded by `memory_mib`, `cpu_percent` and `pids_max` under
`service_map_policy.worker_limits`. Limits cannot exceed the host's ceilings.

Workers require cgroups by default. Their parent defaults to
`/sys/fs/cgroup/<jailer_cgroup_parent>-services`. Firemage creates missing parent
components and enables `cpu`, `memory` and `pids` only where it owns the change.
It refuses its own cgroup and its ancestors/descendants. It does not enable
controllers on populated cgroups or existing systemd units; provision those
separately. Doctor reports conflicts. `require_cgroup = false` with no explicit
parent disables these protections for constrained test hosts.

| Additional access | Required host grant |
| --- | --- |
| Limit a listener grant to accounts | `owners = ["UUID", ...]` |
| Non-loopback bind | `allow_public = true` |
| Port below 1024 | `allow_privileged = true` |
| UDP | mode `udp` and `allow_udp = true` |
| Unverified backend TLS | `allow_insecure_tls = true` |

UDP services require the Linux nftables `nft_tproxy` and `nft_socket` modules,
with transparent proxying and defragmentation support for the selected guest
address family. Activation fails if
these are unavailable. The return guard pins the approved receiving socket so
a crashed daemon cannot expose its reused UDP port to guest traffic. Fragmented
datagrams remain subject to the configured size and bandwidth limits.

Listeners cannot overlap another owner's listener or share a wildcard bind.
Each map has an isolated worker. The parent grants connections only to the
attached managed VM and port. Workers do not receive arbitrary network access,
the host data directory or vault access. UDP sockets stay in the parent so a
worker cannot use `sendto` to redirect traffic. Application bytes received from
the guest remain untrusted.

## Listener modes

| Mode | Routing | Frontend TLS |
| --- | --- | --- |
| `tcp` | One VM port, including SSH | Unchanged bytes |
| `udp` | One VM port, bounded idle associations | Unchanged datagrams |
| `tls-passthrough` | Exact visible SNI hostname | Terminated by the guest |
| `tls-stream` | Exact SNI hostname, opaque application stream | Terminated by Firemage |
| `http` | Exact Host/authority hostname per request | Optional termination |

TLS passthrough does not inspect encrypted application traffic. It does not
provide HTTP path routing or STARTTLS. TLS stream ALPN is explicit. HTTP
listeners reject CONNECT and unknown upgrades; WebSockets require
`websocket = true` on the route. HTTPS routes require the request authority to
match the TLS routing context. Incoming forwarded headers are replaced.
HTTP routing forwards guest requests over HTTP/1.1. Use raw TCP, TLS stream or
TLS passthrough for protocols that require end-to-end HTTP/2.

TLS identities refer to named secrets containing PEM certificate chains and
private keys. A listener may select different identities for different SNI
hostnames. Certificate expiry is displayed as metadata. Firemage does not
request ACME certificates or rotate them automatically. Worker initialization,
including certificate material, is bounded to 128 KiB. Oversized configurations
are rejected before activation.

Backend connections always use the managed guest address. `server_name` is
used for TLS verification, never to resolve an alternative destination.
`backend.mode = "plain"` forwards decrypted bytes. TLS backends support
`system`, `ca`, `certificate-pin`, `public-key-pin` and explicitly permitted
`insecure` trust. Pin hashes are hexadecimal SHA-256. Custom CA certificates
are also secret references. There is no fallback to insecure verification.

See [service map examples](service-map.toml.example) for the TOML format.

## CLI and portable documents

```sh
firemage service-map create --file service.toml
firemage vm service attach app web app
firemage service-map status web
firemage vm service list app
firemage service-map export web --output service.toml
firemage service-map update web --file service.toml --revision 2
firemage vm service detach app web app
```

Service-map edits use optimistic revisions. VM attachment edits compare the
previous attachment list before saving. If a saved map cannot activate, Refresh
an affected VM to retry. For an unattached map, reload it and save to retry or
disable it, or delete it. `vm create --service web:app` attaches
a named route; repeat the option for more routes. In a portable VM document:

```toml
version = 1
services = [{ name = "web", route = "app" }]
[vm]
name = "app"
```

Raw VM specs use `services = [{ service_map_id = "UUID", route_id = "UUID" }]`.
Manifests use `[[service_maps]]`, inline or `file = "service.toml"`, followed by
VM documents with named references. Reapplying retains IDs for matching route
names. TLS secret names must be declared in the manifest; exported manifests
never contain their values. `manifest add service-map FILE` adds a definition.

The same catalog and attachment commands work under `firemage direct -d DIR`.
CRUD commands persist configuration. The foreground VM run owns forwarding
workers, which end with that run. Services require a managed VM network.

## Monitoring

`monitoring = "metadata"` opts a map into recording; the default is `off`.
The map's Traffic view and the VM's Services view show route/run attribution,
protocol, lifecycle, byte totals and bounded HTTP metadata. Query values,
headers, message contents, keys and certificates are not recorded. Client
addresses require the host's `record_client_addresses = true` option.

```sh
firemage service-map events web --protocol http
firemage vm service events app --run latest
firemage service-map export-events web --output services.jsonl
firemage service-map clear-events web --yes
```

Exports are paginated JSON Lines. VM history remains queryable after detaching
a map route. Each map retains up to 10,000 records; existing sessions continue
updating at the limit. Disable the map before clearing its history.
UDP monitoring records associations and byte totals. Limits bound connections,
handshakes, rates, datagram sizes, associations and response amplification.
