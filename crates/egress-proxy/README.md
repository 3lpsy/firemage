Embedded HTTP proxy and TCP tunnel listeners for isolated VM egress.

Batch registration replacement binds new listeners before changing routes and
cancels and joins old connections so permission revocation covers existing streams.

- Listener identity is gateway address, port and registered guest source IP; unregister revokes connections and releases unused ports.
- HTTPS CONNECT always terminates TLS for per-request policy checks. The persisted private CA signs guest-facing certificates; upstream TLS remains verified.
- DNS resolves once per connection, and approved numeric destinations are used through authenticated HTTP/HTTPS CONNECT or SOCKS5 proxies. Upstream failure never falls back to direct access.
- Credential injection and request signing run after authorization. Request bodies are limited to 16 MiB; responses stream, including server-sent events. Each rule's `timeout_secs` (default 120) bounds the wait for upstream response headers; a timeout answers 504 with a `failed` row, denials answer 403.
- Gateway firewall and source-IP enforcement belong to the runtime. Guests must explicitly trust the exported public CA.
- `EgressManager::new_with_sink` installs one `EgressSink` per manager: every request, CONNECT denial and tunnel session becomes a `ProxyEvent` keyed by VM id, with request headers snapshotted before credential injection (policy-written and sensitive names `<redacted>`), query values dropped to names, bytes and duration from a counting body and stream wrappers. `new` keeps a no-op sink.
