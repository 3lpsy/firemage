Authenticated Firemage API client for HTTPS and Unix sockets.

- Remote HTTP is restricted to loopback; HTTPS supports a private CA certificate.
- JSON requests and binary uploads share bearer authentication and error handling.
- Binary downloads enforce the caller's byte limit, including chunked responses.
- Redirects are disabled to keep credentials on the configured endpoint.
- WebSocket upgrades (`websocket.rs`) reuse the authenticated HTTP client, including its CA, proxy policy and Unix socket, and check the accept key and subprotocol. Mount channels relay bounded opaque bytes to a local worker.
- `ShellChannel` mints a bearer shell ticket, upgrades, waits for guest readiness and hides the JSON/base64 frames behind `send_input`, `resize`, `close`, `detach`, `is_created` and `next() -> ShellEvent`; the ticket URL must match the requested VM. A writer task sends client frames from a bounded queue (`input()` hands out a `ShellInput`), so output is read while the guest holds a paste back. `shell_sessions` and `kill_shell_session` manage named sessions.
- Ordinary calls have a request deadline; mount synchronization and VM lifecycle calls use server-enforced transfer budgets while keeping a bounded connection handshake.
- Typed service-map CRUD, VM attachment and traffic methods validate IDs and encode filters; optimistic revisions protect edits.
- VM helpers expose update capabilities, conditional full-spec saves, and explicit live monitoring changes.
- Typed asset helpers import Git sources, force refresh, and read or update revisioned source configuration. Authentication fields contain Secret references; asset IDs are checked before URL construction.
- Typed Hardware methods cover inventory, enrollment, bounded discovery, live VM grants and paged activity. IDs are validated before URL construction.

- Third-party HTTP defaults use Direct and system trust. API proxy settings, bearer tokens, socket paths and CA trust never configure the CLI identity-provider connection. The CLI builds its device-flow transport from local `client_oidc` settings.
