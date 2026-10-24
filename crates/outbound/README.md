Construct HTTP clients with explicit upstream routing and TLS policy.

- Reuses the HTTP, HTTPS and SOCKS proxy credential and certificate types used by egress routes.
- Required proxies fail closed. Environment variables and redirects cannot silently change the route.
- Callers may pin validated DNS results and retain responsibility for endpoint authorization.
- `PublicResolver` keeps server downloads on public addresses unless the host matches an allowlisted IP, name or `*` glob. Globs never match IP literals or reach loopback, link-local or host addresses.
- IMDS has a separate direct client with short timeouts and no redirects.
- The shared socket transport sends pinned IPs through CONNECT or SOCKS while checking TLS against the original hostname. Catalog and S3 requests use it to preserve destination restrictions.
- TLS uses public roots plus the host trust store. `SSL_CERT_FILE` and `SSL_CERT_DIR` configure process-wide trust for destinations and HTTPS proxies; unreadable or empty explicitly configured trust fails closed. Additional proxy and destination CA material stays scoped to its respective TLS handshake.

- `send_target` sends bounded API requests through an explicit address or proxy-resolved name, keeps proxy and destination CA trust separate, and bounds the complete request and response with one deadline. It returns redirects without following them.
- `SocksUdpAssociation` negotiates on caller-owned sockets, pins an approved relay and stops I/O when its TCP control channel ends. Callers authorize each destination and reply before forwarding.
- `UdpPortPool` charges active and retired sockets to one budget. It holds ports for 120 seconds after retirement and after startup. Keep one pool per reserved range alive for the daemon lifetime; revoke network grants before dropping a lease. This reduces delayed-packet exposure but cannot identify stale packets after an identical tuple is eventually reused.
