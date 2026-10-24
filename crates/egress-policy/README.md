Serializable per-VM egress policy, shared by the service and desktop UI.

- HTTP rules by host and method globs (`*.example.com`, `P*`), scheme (`any`/`http`/`https`), optional port, path prefix and `timeout_secs` (1-3600, default 120) for the upstream header wait; `action = deny` overrides allows and unmatched requests are denied. `decide()` picks the rule, `is_connect_allowed()` gates CONNECT.
- `clients` scopes a rule to client labels (`is_client_label`); empty matches every request, including unlabelled ones. Allow-only `rewrite_host` sends an exact virtual host to a real one (`upstream_host()`); deny rules are also checked against that real host.
- HTTP private destinations require explicit IP/CIDR approval. TCP tunnels use fixed targets.
- Named credential references, AWS SigV4/HMAC signing, and optional HTTP/HTTPS/SOCKS5 upstream proxy.
- `validate()` rejects malformed rules and conflicting listener ports; `secret_names()` collects owner-scoped references.
- Each allow rule and TCP tunnel selects default, direct, a catalog proxy reference, or an inline proxy. Denies carry no route. Runtime resolves references before registration; unresolved routes are rejected.
- WebSockets require an explicit per-allow-rule object and GET-compatible methods. Idle timeout defaults to 300 seconds (10-86400); handshake and Origin headers cannot be injected or signed over.
- Tunnel destinations are typed TCP host/port or a named Unix grant. Serialization keeps existing TCP fields; Unix uses `target_unix`, permits only direct routing, and rejects IP filters or host capabilities.
- `expand_client_templates()` turns `{client}` in secret names (headers, signing keys, inline proxy credentials) into one rule per listed client, in place. Policy files expand before storing; a template never reaches the proxy.
