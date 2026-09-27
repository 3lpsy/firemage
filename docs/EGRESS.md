# Egress

An egress policy is the allowlist a `firemage-only` VM's traffic must pass; policies and upstream proxies are reusable catalog resources shared by many VMs.

## How it fits together

The guest sees one HTTP proxy on the network gateway (port 3128 by default) and, optionally, TCP tunnel ports. Every other destination is dropped by the [network](NETWORKS.md) policy. The proxy decides each request against the policy's HTTP rules, injects credentials the guest never holds, and forwards through an optional upstream proxy. HTTPS is intercepted: the guest gets the public Firemage CA at `/firemage/input/firemage/ca.pem`, managed images trust it and export the usual proxy variables, and the same rules apply to the decrypted request. Upstream certificates are still verified. Clients that pin certificates or carry their own trust store must import the CA or they cannot leave the guest.

## HTTP rules

A request matches a rule when every part matches:

| Part | Values | Notes |
| --- | --- | --- |
| `host` | Hostname, IP or glob (`*.crates.io`, `*`) | `*` matches any run of characters, dots included; `*.example.com` does not match `example.com` |
| `scheme` | `any` (default), `http`, `https` | `any` covers both |
| `port` | Number or unset | Unset means the scheme's default, 80 or 443 |
| `methods` | Upper-case globs (`GET`, `P*`, `*`) | Empty means every standard method |
| `path_prefix` | `/`, `/api/v1/` | Prefix match |
| `action` | `allow` (default), `deny` | Deny rules override allow rules; a request no allow rule matches is denied (implicit deny) |
| `headers` | Name to literal or `{ secret, prefix }` | Injected before forwarding, replacing what the guest sent; allow rules only |
| `signing` | `hmac_sha256` or `aws_sigv4` | Keys are secret references; allow rules only |
| `allowed_ips` | CIDRs | Required when the host resolves the destination to a private address; the resolved address is pinned to the connection. Through an upstream proxy the name is handed to the proxy unless `allowed_ips` is set, which makes the host resolve and pin it |
| `timeout_secs` | 1 to 3600, default 120 | How long the proxy waits for the upstream's response headers; a slow upstream answers `504`, a denial `403` |

Header injection and signing are how a guest calls an authenticated API without ever holding the credential: the value lives in the owner's secret vault, the proxy adds it, and [monitoring](MONITORING.md) records the header as redacted. `hmac_sha256` signs `METHOD\nPATH?QUERY\nUNIX_TIMESTAMP\nSHA256(body)` into a configured header with the timestamp in `x-firemage-date`; `aws_sigv4` uses the official AWS signer with `region`, `service`, `access_key`, `secret_key` and optional `session_token`. Signed bodies are limited to 16 MiB.

A build pipeline that may read a package registry and publish a release through a CI API, but nothing else, looks like this:

```toml
alias = "build-egress"
upstream_proxy = "corporate"          # optional, by alias

[policy.http]
port = 3128

[[policy.http.rules]]
host = "*.crates.io"
methods = ["GET"]

[[policy.http.rules]]
host = "api.example.com"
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
```

## TCP tunnels

A tunnel maps a gateway port to one fixed host and port and carries raw TCP; nothing is inspected or rewritten. It is the way to reach SSH, a database or any non-HTTP service: the guest connects to `gateway:15022` and lands on `git.example.com:22`. Optional `allowed_ips` pins the resolved address. Tunnel sessions are recorded with bytes each way.

## Upstream proxies

A catalog upstream proxy (`http://`, `https://` or `socks5://`, credentials from secrets, optional private CA from a secret) is selected by alias in a policy. A server can also set a default upstream; a policy with `inherit_upstream = false` connects directly instead. Upstream failures never fall back to a direct connection. The upstream resolves destination names itself, so the host needs neither DNS nor a route for them; a rule or tunnel with `allowed_ips` makes the host resolve and pin the address before handing it to the upstream.

## CLI

```sh
firemage secret set release-token --stdin < token.txt
firemage upstream-proxy create --alias corporate --endpoint http://proxy.example.com:3128 \
  --proxy-username build --password-secret proxy-password
firemage egress create --alias build-egress --upstream-proxy corporate \
  --rule "GET any://*.crates.io/" \
  --rule "GET,POST https://api.example.com/v1/releases Authorization=bearer:release-token" \
  --rule "deny * https://api.example.com/v1/releases/delete" \
  --tunnel ssh:15022:git.example.com:22
firemage vm egress assign builder build-egress
firemage vm egress status builder
```

A `--rule` is `[deny] METHODS SCHEME://HOST[:PORT]/PATH` followed by optional `Name=bearer:SECRET` or `Name=secret:SECRET[:PREFIX]` headers (percent escapes allowed in the prefix), `ips=CIDR[,CIDR]` for private destinations, and `timeout=SECS` to change the 120 second wait for upstream response headers; deny rules take none of these. `--file POLICY.toml` takes the document above, `--replace` updates an existing alias, and `--upstream-proxy` names a proxy by alias. Assigning a policy to a running VM switches its routes in place; `vm egress clear` removes the binding and `vm egress status` shows the effective proxy and tunnel endpoints.

## Related

[Networks](NETWORKS.md), [Monitoring](MONITORING.md) for the recorded verdicts, [Config](CONFIG.md) for the server default upstream and the egress CA.
