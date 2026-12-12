# Egress

Egress policies control HTTP requests, SOCKS5 destinations and fixed TCP or
Unix-socket tunnels for VMs on a `firemage-only` [network](NETWORKS.md).
Policies and upstream proxies are reusable catalog resources.

## How it fits together

The guest connects to gateway listeners: HTTP on port 3128 by default, SOCKS5
on port 1080 when an attached policy allows it, and configured tunnel ports.
The network blocks other outbound destinations, apart from explicit service
and hardware grants.

HTTP rules inspect requests and can inject credentials from Secrets. HTTPS
uses interception with the public Firemage CA at
`/firemage/input/firemage/ca.pem`; upstream certificates are still verified.
Clients with a separate trust store must import this CA. Certificate pinning
can prevent intercepted HTTPS from working. SOCKS5 and tunnels relay bytes
without HTTP inspection or credential injection.

The guest exports HTTP proxy variables and points `SSL_CERT_FILE`,
`REQUESTS_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS` and `CURL_CA_BUNDLE` at the CA.
`no_proxy` and `NO_PROXY` default to `localhost,127.0.0.1,::1`. VM environment
values can replace them; setting one case mirrors it to the other. Firemage
controls the proxy and CA variables.

Managed OCI guests also install the CA into system trust when
`update-ca-trust` or `update-ca-certificates` is available. Other images must
install it themselves. A Persistent root disk retains that trust anchor after
moving to another network. See [SOCKS5 endpoints](#socks5-endpoints) for its
separate guest variable.

## Ordered attachments

VM specs store `egress_policies = ["POLICY_ID", ...]`; portable VM documents use
`egress_policy_aliases = ["forge", "storage", ...]`. The list has at most 32
unique, owned policies. An explicit manifest list replaces its inherited list;
`append.egress_policy_aliases` adds to the end, and omission preserves the base.
Inline egress and catalog attachments are mutually exclusive.

HTTP and SOCKS denies apply across all attachments within their respective
protocols. The first matching allow in attachment and rule order supplies the
connection and any HTTP credentials. HTTP trust remains local to the selected
rule's policy; rewritten hosts are also checked against all HTTP denies.
Tunnel names and listener ports must be unique across the combined policy.
The HTTP listener port belongs to the VM.

The VM's Egress Policy page can add, remove and reorder attachments. Apply
saves the list; Refresh discards unsaved edits. The CLI equivalent is
`firemage vm egress assign VM POLICY...`, which replaces the ordered list.
`firemage vm egress status VM` shows effective listeners, rule origins and
applied policy revisions.

Policy edits validate every affected VM and apply to running VMs, closing
existing egress connections. Referenced policies cannot be deleted. Portable
files should use plural attachment fields; legacy singular input is accepted
only where it cannot replace a multi-policy list.

## Address families

A dual-stack VM gets a listener on each configured gateway. Both listeners
share one VM registration, connection budget, credentials and cancellation.
Status lists all endpoints; the primary endpoint is IPv4 on dual-stack and
IPv6 on IPv6-only. IPv6 URLs use brackets, for example `http://[fd77:2::1]:3128`.
The guest hostname `gateway.firemage.internal` selects the primary gateway.

The guest and destination families are independent. Either guest family can
use IPv4 or IPv6 HTTP, HTTPS, WebSocket and TCP destinations, configured
upstream proxies, and authorized Unix sockets. Direct DNS resolution happens
once; connection setup tries only approved answers under one total deadline.
A failed IPv6 answer can fall back to an approved IPv4 answer. When an upstream
owns DNS, Firemage cannot validate answers that upstream does not expose.

Numeric deny rules compare IP identities, including equivalent IPv6 spellings
and IPv4-mapped IPv6. `::/0` authorizes native IPv6 destinations only. A mapped
CIDR such as `::ffff:192.0.2.0/120` becomes `192.0.2.0/24`; mapped prefixes below
96 are rejected. Scoped destinations such as `fe80::1%eth0` are not supported.
The CLI accepts `NAME:LISTEN_PORT:[IPv6]:PORT` for literal IPv6 tunnels.

## HTTP rules

A request matches a rule when every part matches:

| Part | Values | Notes |
| --- | --- | --- |
| `host` | Hostname, IP or glob (`*.crates.io`, `*`) | `*` matches any run of characters, dots included; `*.example.com` does not match `example.com` |
| `scheme` | `any` (default), `http`, `https` | `any` covers both |
| `port` | Number or unset | Unset means the scheme's default, 80 or 443 |
| `methods` | Upper-case globs (`GET`, `P*`, `*`) | Empty means every standard method |
| `path_prefix` | `/`, `/api/v1/` | Whole-segment prefix of the [canonical path](#paths): `/v1/releases` matches `/v1/releases` and `/v1/releases/1`, not `/v1/releasesX`. Deny rules ignore case |
| `action` | `allow` (default), `deny` | Deny rules override allow rules; a request no allow rule matches is denied (implicit deny) |
| `headers` | Name to literal or `{ secret, prefix }` | Injected before forwarding, replacing what the guest sent; allow rules only. Sent only over HTTPS unless `scheme = "http"` |
| `signing` | `hmac_sha256`, `aws_sigv4` or `aws_provider` | Use Secret references or an owned AWS credential provider; allow rules only |
| `client_identity` | Credential ID and optional server trust ID | Exact HTTPS allow rules only; the VM also needs a credential grant. See [Credentials](CREDENTIALS.md#https-client-certificates) |
| `allowed_ips` | CIDRs | Restrict pinned destination addresses; empty permits public destinations. Requires Server DNS. Policy files can set a [default](#policy-files). |
| `connection` | Explicit Direct or catalog proxy route, with optional DNS override | Required on allow rules; see [connections and DNS](#connections-and-dns) |
| `timeout_secs` | 1 to 3600, default 120 | How long the proxy waits for the upstream's response headers; a slow upstream answers `504`, a denial `403` |
| `websocket` | Omitted (disabled), `{}` or `{ idle_timeout_secs = 300 }` | Explicit WebSocket permission on an allow rule; idle timeout is 10 to 86400 seconds |
| `clients` | Client labels (`["claude"]`) | Empty (default) matches every request. See [client labels](#client-labels) |
| `rewrite_host` | Hostname or IP | Allow rules with an exact `host` only; the proxy connects to this host instead. See [virtual hosts](#virtual-hosts) |

Header injection and signing let a guest call an API without holding its
credential. Values come from the owner's vault and are redacted from monitoring.
`hmac_sha256` signs `METHOD\nPATH?QUERY\nUNIX_TIMESTAMP\nSHA256(body)` and puts
the timestamp in `x-firemage-date`. `aws_sigv4` takes `region`, `service`,
`access_key`, `secret_key` and an optional `session_token`. `aws_provider` takes
`provider`, `region` and `service`; see [AWS providers](CREDENTIALS.md#aws-providers).

Signed bodies are buffered, at most 16 MiB each and 256 MiB across VMs. Other
bodies stream; an upload with no data for 60 seconds fails. Rules with headers
or signing and `scheme = "any"` reject plaintext HTTP and WebSocket requests.
Set `scheme = "http"` only when sending those credentials in cleartext is intended.

This policy permits registry reads, authenticated release API requests and SSH:

```toml
alias = "build-egress"

[policy.http]
port = 3128

[[policy.http.rules]]
host = "*.crates.io"
connection = { route = { mode = "proxy", proxy = "corporate" } }
methods = ["GET"]

[[policy.http.rules]]
host = "api.example.com"
connection = { route = { mode = "direct" } }
scheme = "https"
methods = ["GET", "POST"]
path_prefix = "/v1/releases"

[policy.http.rules.headers.Authorization]
secret = "release-token"
prefix = "Bearer "

[[policy.http.rules]]
action = "deny"
host = "api.example.com"
path_prefix = "/v1/releases/delete"

[[policy.tunnels]]
name = "ssh"
listen_port = 15022
target_host = "git.example.com"
target_port = 22
connection = { route = { mode = "proxy", proxy = "corporate" } }
```

## Policy files

`egress create|update --file` and manifest `[[egress]]` entries expand these
file conveniences before storage. `egress get` shows the resulting policy.

- `${NAME}` reads the CLI environment; `$$` produces one dollar. Keep secret
  values in the vault. See [manifest interpolation](MANIFESTS.md#schema).
- `{client}` in a header or signing secret name expands a rule into one rule
  per `clients` label. Other braces are rejected. Manifests must declare every
  expanded secret in `[[secrets]]`.
- A non-empty `[policy.http] allowed_ips` supplies the default for allow rules
  without that key. Explicit rule lists win, including `[]`. Wildcard hosts
  must set their own list. Denies and tunnels do not inherit it.
- `upstream_ca_pem` accepts PEM text or `{ file = "ca.pem" }`.

A VM document's inline `egress` is stored as written, without this expansion.
CIDR lists require Server DNS; see [connections and DNS](#connections-and-dns).

```toml
alias = "agents"

[policy.http]
allowed_ips = ["100.64.0.0/10"]          # private hosts behind a VPN
upstream_ca_pem = { file = "corp-root.pem" }

[[policy.http.rules]]                    # inherits the default
host = "deps.example.com"
scheme = "https"
connection = { route = { mode = "direct" } }

[[policy.http.rules]]                    # public, opts out
host = "*"
methods = ["GET", "HEAD"]
allowed_ips = []
connection = { route = { mode = "direct" } }
```

## Upstream trust

`[policy.http] upstream_ca_pem` adds certificates to the roots used to verify
upstream HTTPS. In policy files it accepts `{ file = "ca.pem" }`, resolved
relative to the file naming it. The certificate file must remain inside that
directory and contain at most 64 KiB of public PEM certificates. Firemage stores
the text without interpolation. `manifest add egress --inline` refuses policies
whose CA comes from a file.

## Paths

Rules match the canonical form of a request path, and the proxy forwards that same form
so the upstream sees what was checked. Escaped unreserved characters are decoded (`%64`
becomes `d`), other escapes are upper-cased and repeated slashes collapse (`//` becomes
`/`). Requests with `;`, `\`, `.` or `..` segments, or escaped `\`, `%` or control
bytes, are denied. The query string is forwarded unchanged.

An escaped `/` (`%2F`, as in `/@scope%2Fname`) is forwarded escaped and stays part of
its segment for allow rules. Prefixes are literal and match whole segments, so
`/a%2Fb` is outside a rule for `/a/b`, and deny rules also match the decoded spelling
`/a/b`. The parts it separates must not be empty, `.` or `..`, so an upstream that
decodes it still lands under the prefix that allowed the request.

## Client labels

Programs in one VM can get different credentials for the same host. Each one picks a
client label as its proxy URL username, and the proxy ignores the password:

```sh
export http_proxy=http://claude:x@gateway.firemage.internal:3128
export https_proxy=$http_proxy
```

A rule with `clients` matches only requests carrying one of those labels; a rule without
`clients` matches every request. In a policy file, `{client}` in a secret name writes
one rule per label:

```toml
[[policy.http.rules]]
connection = { route = { mode = "direct" } }
host = "git.example.com"
scheme = "https"
clients = ["claude", "codex"]
headers = { Authorization = { secret = "forge-pat-{client}", prefix = "token " } }

[[policy.http.rules]]
connection = { route = { mode = "direct" } }
host = "git.example.com"
scheme = "https"
methods = ["GET"]
```

The first rule expands to one rule and secret reference per label. Put client
rules before generic rules for the same host. A request without a username
matches only rules without `clients`; deny rules can also select labels.

Labels contain 1 to 32 lowercase letters, digits or hyphens and cannot begin
with a hyphen. Invalid labels or malformed proxy authorization return `403`.
HTTPS uses the CONNECT label; plaintext HTTP sends it on each request.
Firemage never forwards the proxy authorization header upstream.

Include a placeholder password such as `claude:x@`. Clients waiting for a `407`
challenge will not send a label, because Firemage never issues that challenge.
For git, set `GIT_HTTP_PROXY_AUTHMETHOD=basic` or `http.proxyAuthMethod=basic`.
Labels are unauthenticated; every process in the VM can select any label.

## Virtual hosts

`rewrite_host` lets several rules reach one service with different credentials. The
guest requests a virtual host; the rule matches it and the proxy connects to
`rewrite_host` instead:

```toml
[[policy.http.rules]]
connection = { route = { mode = "direct" } }
host = "claude.cli.example.com"
rewrite_host = "cli.example.com"
scheme = "https"
headers = { Authorization = { secret = "cli-token-claude", prefix = "Bearer " } }
```

DNS, address checks, routing, TLS verification and the `Host` header use the
real host. The request port stays unchanged. The guest receives a Firemage
certificate for the virtual host, which needs no DNS record. The proxy checks
denies against both names. Only exact-host allow rules can rewrite; the same
behavior applies to WebSocket upgrades.

## WebSockets

WebSockets require an explicit opt-in on the first matching HTTP allow rule. Existing
policies keep upgrades disabled. A later enabled rule does not override an earlier
matching rule, and deny rules still take precedence. `ws` uses HTTP rules and `wss`
uses HTTPS rules; the handshake must allow GET.
The [example policy](egress-websocket.toml.example) enables only its realtime rule.

```toml
[[policy.http.rules]]
host = "events.example.com"
scheme = "https"
methods = ["GET"]
path_prefix = "/realtime"
websocket = { idle_timeout_secs = 300 }
connection = { route = { mode = "proxy", proxy = "corporate" } }
```

The connection uses the rule's selected upstream and destination CIDRs. No extra
switch is needed on the upstream proxy. HTTP/HTTPS proxies must permit CONNECT to
the destination port; SOCKS5 works through the same routing configuration. Proxy
failure never falls back to a direct connection.

Header injection and signing apply to the opening handshake. After a valid upgrade,
Firemage relays bytes with bounded buffers, including binary messages, fragmentation,
ping/pong and negotiated compression. It does not inspect or authorize individual
messages. The idle timeout resets on traffic in either direction; there is no total
connection-duration limit. Stopping the VM or replacing its policy closes existing
connections, so applications must reconnect. Other upgrade protocols and HTTP/2
extended CONNECT are unsupported.

Configure the guest's WebSocket client to use the gateway HTTP proxy. Some libraries
ignore proxy environment variables. For `wss`, trust the supplied Firemage CA just
as for intercepted HTTPS. WebSocket connection metadata appears in the existing
Network HTTP view when VM network monitoring is enabled; message content is not
recorded there.

## TCP tunnels

A tunnel maps a gateway port to one fixed host and port and carries raw TCP.
For example, a guest connecting to `gateway.firemage.internal:15022` reaches
`git.example.com:22`. Use tunnels for SSH, databases and other fixed services.
They require an explicit connection and follow the address restrictions in
[connections and DNS](#connections-and-dns). Monitoring records session bytes
in each direction.

## Connections and DNS

Every HTTP or SOCKS allow rule and TCP tunnel needs an explicit `connection`.
Deny rules have no forwarding settings. Unix tunnels use local connections.
CLI rule flags default to Direct; policy files must spell out the connection.
The same connection format applies to other outbound resources, including
mounts and remote downloads.

```toml
connection = { route = { mode = "direct" } }
```

Or select a catalog proxy:

```toml
connection = { route = { mode = "proxy", proxy = "corporate" }, dns = "server" }
```

Egress policy files and portable manifests accept proxy aliases. API requests
and other resource files use proxy UUIDs unless their command explicitly
resolves aliases.
The resource's `dns` overrides the proxy's setting; omission inherits it.
Direct always uses Server DNS. A proxy failure never falls back to Direct.

| DNS mode | Resolution and enforcement |
| --- | --- |
| `server` | Firemage resolves the destination, checks allowed addresses and pins them before connecting, directly or through the selected proxy. |
| `proxy` | The upstream resolves the hostname. Firemage requires a host-configured grant for that owner, proxy and destination name, matched by UUID or by username and proxy alias. It cannot inspect the returned addresses. |

Proxy DNS cannot enforce `allowed_ips` or SOCKS destination CIDRs. Use Server
DNS for those rules. Host grants accept exact lowercase DNS names or
`*.example.com` suffixes, which exclude the bare domain. They do not grant
unrestricted name resolution. Forbidden IP literals, localhost and known
metadata names remain blocked. The upstream operator must restrict the
addresses returned for delegated names.

Without `allowed_ips`, HTTP and hostname-based SOCKS rules permit public
addresses only; TCP tunnels also permit private networks. These defaults
exclude loopback, link-local and the host's own addresses. Explicit
`allowed_ips` restricts resolution to those CIDRs and can authorize private
or host-local destinations. A SOCKS network selector supplies its own CIDR
when `allowed_ips` is empty. Other resource types can impose additional
restrictions, such as the metadata and link-local ban on remote downloads.

Host grants live in [Configuration](CONFIG.md#outbound-access), outside policy
and proxy catalog permissions. A grant that names a proxy alias follows
renames: renaming the proxy away refuses Proxy DNS on its next connections. Global proxy defaults and inherited routes
are retired; existing installations with those settings require the documented
offline migration before use.

## Upstream proxies

Catalog proxies support HTTP, HTTPS and SOCKS5, secret-backed authentication
and private proxy CAs. A rule's upstream HTTPS trust and the proxy's own TLS
trust are separate. Proxy and secret references must belong to the policy
owner. Set `dns` explicitly in proxy files. Omission retains the legacy `proxy`
default, while CLI field flags default to `server`.

Editing a proxy updates its dependent rules and tunnels. Referenced proxies
cannot be deleted. HTTP routing follows each decrypted request, so paths on
the same HTTPS host can select different proxies.

Changing the VM's HTTP listener port requires a stop and restart because its
proxy environment is set at boot. Policy and proxy catalog edits preserve that
port. Live changes close existing egress connections; clients must reconnect.

## CLI

```sh
firemage secret set release-token --stdin < token.txt
firemage secret set proxy-password --stdin < proxy-password.txt
firemage upstream-proxy create --alias corporate --endpoint http://proxy.example.com:3128 \
  --proxy-username build --password-secret proxy-password
firemage egress create --alias build-egress \
  --rule "GET any://*.crates.io/ route=proxy:corporate" \
  --rule "GET,POST https://api.example.com/v1/releases Authorization=bearer:release-token route=direct" \
  --rule "deny * https://api.example.com/v1/releases/delete" \
  --tunnel "ssh:15022:git.example.com:22 route=proxy:corporate"
firemage vm egress assign builder build-egress
firemage vm egress status builder
```

A `--rule` starts with `[deny] METHODS SCHEME://HOST[:PORT]/PATH`. Allow rules
accept headers as `Name=bearer:SECRET` or `Name=secret:SECRET[:PREFIX]`, plus
`ips=CIDR[,CIDR]`, `timeout=SECS`, `route=ROUTE`, `dns=server|proxy`,
`clients=LABEL[,LABEL]` and `rewrite=HOST`. Deny rules accept only `clients=`.

Routes are `direct`, `proxy:ALIAS` or `proxy-id:UUID`. Omission selects Direct.
Tunnel destinations accept the same route option and `ips=CIDR[,CIDR]`.
Percent-encode spaces in header prefixes and proxy aliases, such as
`proxy:package%20cache`.

Use `--file POLICY.toml` for a [policy file](#policy-files), and `--replace` to
update its existing alias. Commands also work under `firemage direct -d DIR`.
`vm egress clear` removes all policy attachments; `vm egress status` shows the
effective rules and routes.

Allow rules also accept `websocket=true|false` and `websocket-idle-timeout=SECONDS`.
The idle option requires explicit `websocket=true`, in either order:

```sh
firemage egress create --alias realtime \
  --rule "GET https://events.example.com/realtime websocket=true websocket-idle-timeout=300 route=proxy:corporate"
```

## Host Unix sockets

A tunnel can connect its guest-facing TCP port to one named host Unix stream socket.
Host grants are empty by default. Define an exact grant in the daemon's configuration:

```toml
[[server.unix_tunnel_grants]]
name = "usbmuxd"
path = "/run/usbmuxd"
owners = ["11111111-1111-4111-8111-111111111111"]
uid = 1000
gid = 1000
peer_uid = 0
```

Use the actual Firemage owner UUID and host client UID/GID. Client UID/GID must be
nonzero; `peer_uid` is the socket listener UID reported by `SO_PEERCRED` and may
be root. The socket inode must have that owner too. Omit `peer_uid` to discover it
from the socket owner, with the rules in [Hardware](HARDWARE.md#socket-identity);
`egress unix-grants` shows administrators the uid a connection would require and
whether it was configured or discovered. The connector
checks filesystem permissions under the client identity. Root daemons clear
supplementary groups. Non-root direct execution can use only its own UID/GID and
retains existing supplementary groups. Parent directories must be owned by root
or the peer and must not be group/other writable. Symlinks are refused, including
`/var/run`; use the canonical `/run` path.

In direct mode, place the same block in `<data-dir>/firemage.toml` and use the fixed
owner `00000000-0000-4000-8000-000000000000`. Host grants require a daemon restart or
reopening the direct runtime. Remote configuration edits cannot create or expand
grants. There is no administrator bypass for VM owners.

The portable policy contains the grant name only:

```toml
[[policy.tunnels]]
name = "usbmuxd"
listen_port = 27015
target_unix = "usbmuxd"
```

CLI equivalent: `--tunnel 'usbmuxd:27015:unix://usbmuxd'`. TCP's existing
`NAME:PORT:HOST:PORT` syntax is unchanged. Unix destinations use direct local
connections. IP filters and proxy routes are invalid for Unix destinations.

`firemage egress unix-grants` lists authorized names with `present`, `missing`, or
`unavailable` metadata observations. Present does not prove the service accepts
connections. A configured socket can be absent while its service starts. Each
new connection resolves the path afresh, pins its inode, and checks the service's
peer UID before forwarding bytes. A policy can be saved with a missing socket,
and an unavailable saved grant can be removed or replaced.

Policy edits apply live and close existing tunnel connections. VM stop and daemon
shutdown also drain tunnels and pending connectors. Monitoring records the tunnel
name, `unix:<grant>`, bytes and duration, without host paths or identities.

Unix tunnels carry byte streams, not file descriptors, guest process
credentials, datagrams or seqpacket messages. Granting a socket exposes its
whole service. Use [Hardware](HARDWARE.md) for device-scoped access.

## SOCKS5 endpoints

Attached SOCKS allow rules enable TCP CONNECT, UDP ASSOCIATE or both on the
VM gateway. Removing the last allow rule removes the endpoint. There is no
separate enable switch. The default port is 1080; existing VM `socks_listener`
settings retain their port and limits while policy rules determine transports.

SOCKS rules select a transport, hostname pattern or IP network, and inclusive
port range. All matching denies win, then the first ordered allow supplies
the connection. Unmatched traffic is denied. A hostname rule never authorizes
an IP-only request, and a requested name ending in a dot is refused, as in HTTP.
For Server DNS, network denies also check resolved answers.
A network deny covering the requested transport and port prevents Proxy DNS,
which cannot prove the resolved address is outside that network.

SOCKS relays opaque traffic. Allowing it to an HTTP destination bypasses HTTP
path, method and header restrictions. Use HTTP rules when those restrictions
matter.

Create or edit SOCKS rules in the policy editor, or supply a policy file:

```toml
alias = "service-access"

[[policy.socks]]
transport = "tcp"
destination = { kind = "host", host = "api.example.com" }
ports = { first = 443, last = 443 }
connection = { route = { mode = "direct" } }

[[policy.socks]]
transport = "udp"
destination = { kind = "network", cidr = "192.0.2.53/32" }
ports = { first = 53, last = 53 }
connection = { route = { mode = "direct" } }
```

```sh
firemage egress create --file service-access.toml
firemage vm egress assign builder service-access
```

The second rule demonstrates access to one DNS resolver by IP. It does not
install a guest DNS service or configure `/etc/resolv.conf`. The application
must support SOCKS5 UDP and select that resolver.

Gateway admission identifies the VM. Guest SOCKS negotiation uses no-auth;
BIND is unsupported. When active, the next guest boot publishes
`FIREMAGE_SOCKS5_PROXY` and `/firemage/input/firemage/socks.json` with the endpoint
and enabled transports. Applications opt in explicitly:

```sh
curl --proxy "$FIREMAGE_SOCKS5_PROXY" https://api.example.com/
```

The variable uses `socks5h://`, so the application sends the hostname to
Firemage. The rule's DNS setting then decides whether Firemage or the upstream
resolves it. Existing HTTP proxy variables remain in place. Live policy or port
changes appear in egress status immediately; guest environment changes require
a new boot.

### UDP upstreams and limits

Direct UDP needs no upstream proxy. A proxied UDP rule requires a SOCKS5 catalog
proxy with `udp = {}`. HTTP CONNECT proxies cannot carry UDP. For example:

```toml
alias = "udp-proxy"

[proxy]
url = "socks5://proxy.example.com:1080"
dns = "server"
udp = {}
```

Create it with `firemage upstream-proxy create --file PROXY.toml`, then select
it in a UDP rule's connection. The proxy's negotiated capability is Disabled,
Not checked, Available or Unavailable, with a last-check time. Enabling the
option does not prove that the upstream supports UDP.

By default, an upstream UDP relay must share the verified TCP control peer's
address. A different relay address requires a host `socks_udp_relay_grants`
entry, scoped to owner, proxy and relay CIDRs. Policy and proxy editors cannot
create this grant. See [Configuration](CONFIG.md#outbound-access).

Each UDP association keeps its TCP control connection and a dedicated gateway
relay. Every datagram is authorized. Firemage pins the guest source port and
destination replies, rejects unexpected sources and SOCKS fragmentation, and
expires DNS pins after 60 seconds. Policy changes, credential revocation,
control loss and idle expiry close affected flows.

| Per-VM or association limit | Default |
| --- | --- |
| SOCKS connections per VM | 64 |
| UDP associations per VM | 16 |
| Destination flows per association | 16 |
| Queued datagrams per association | 32 |
| Idle timeout | 300 seconds |
| Combined traffic per connection | 1 GiB |

The shared VM egress limit also caps concurrent connections at 128. Host-wide
relay, socket and queue limits can reject new work before a VM reaches its
own limits.

UDP relays use ports 40000 through 41999 and outbound sockets use 42000 through 49999.
Closed sockets remain reserved for 120 seconds. A new daemon holds both ranges
for the same period; egress status shows the remaining wait. SOCKS5 UDP has no
association identifier, so delayed packets cannot always be distinguished
after eventual port reuse. Applications requiring freshness or authenticity
must authenticate their payloads.

SOCKS metadata appears as `tunnel` events in [Network monitoring](MONITORING.md),
with transport, DNS mode, rule origin and failure reason. Payloads and upstream
credentials are excluded.
