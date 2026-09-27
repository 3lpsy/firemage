Serializable per-VM egress policy, shared by the service and desktop UI.

- HTTP rules by host and method globs (`*.example.com`, `P*`), scheme (`any`/`http`/`https`), optional port, path prefix and `timeout_secs` (1-3600, default 120) for the upstream header wait; `action = deny` overrides allows and unmatched requests are denied. `decide()` picks the rule, `is_connect_allowed()` gates CONNECT.
- HTTP private destinations require explicit IP/CIDR approval. TCP tunnels use fixed targets.
- Named credential references, AWS SigV4/HMAC signing, and optional HTTP/HTTPS/SOCKS5 upstream proxy.
- `validate()` rejects malformed rules and conflicting listener ports; `secret_names()` collects owner-scoped references.
- `inherit_upstream = false` selects direct transport when the server has a default upstream.
