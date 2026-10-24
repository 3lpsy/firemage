Embedded HTTP proxy and TCP tunnel listeners for isolated VM egress.

Batch registration replacement binds new listeners before changing routes and
cancels and joins old connections so permission revocation covers existing streams.

- Listener identity is gateway address, port and the accepted family’s registered guest source IP; unregister revokes connections and releases unused ports.
- Each winning HTTP rule and TCP tunnel uses its own resolved route. Registration rejects unresolved defaults and proxy references.
- HTTPS CONNECT always terminates TLS for per-request policy checks and route selection. The persisted private CA signs guest-facing certificates; upstream TLS remains verified.
- The proxy URL username (`Proxy-Authorization: Basic`) is the client label: per request for HTTP, inherited from CONNECT for HTTPS. No header is unlabelled; malformed values answer 403. The header is never forwarded or recorded.
- A rule's `rewrite_host` replaces the requested host for DNS, CIDR pinning, upstream routes, TLS and `Host`; the guest-facing certificate keeps the requested name.
- Dual-stack frontends share one VM connection budget, cancellation and Unix grants. Host-only broker routes survive ordinary policy edits and have independent cancellation.
- DNS resolves once per connection; approved candidates share a bounded deadline and family fallback. Approved numeric destinations are used through authenticated HTTP/HTTPS CONNECT or SOCKS5 proxies. Upstream failure never falls back to direct access.
- Credential injection and request signing run after authorization. Request bodies are limited to 16 MiB; responses stream, including server-sent events. Each rule's `timeout_secs` (default 120) bounds the wait for upstream response headers; a timeout answers 504 with a `failed` row, denials answer 403.
- Opt-in WebSocket upgrades reuse the selected rule and upstream route. The shared `firemage-http-upgrade` validator checks handshakes before bounded opaque relay; no frames are decoded or captured. The rule timeout covers DNS, secrets and the full handshake, then a separate IO-idle timeout applies. Revocation cancels relay immediately.
- Gateway firewall and source-IP enforcement belong to the runtime. Guests must explicitly trust the exported public CA.
- `EgressManager::new_with_sink` installs one `EgressSink` per manager: every request, CONNECT denial and tunnel session becomes a `ProxyEvent` keyed by VM id, with request headers snapshotted before credential injection (policy-written and sensitive names `<redacted>`), query values dropped to names, bytes and duration from a counting body and stream wrappers. WebSocket handles bind to the opening capture and report cumulative session updates. `new` keeps a no-op sink.
- Upstream socket connection, CONNECT, SOCKS and TLS code is shared with `firemage-outbound`.
- Unix destinations require separate owner-authorized grants. A credential-dropped `firemage-unix-tunnel` helper connects and validates the host socket; the manager owns the relay and awaits helper cleanup during revocation/shutdown. TCP-only registration rejects Unix destinations without grants.
