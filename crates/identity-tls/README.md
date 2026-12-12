# identity-tls

Confined worker that presents a managed HTTPS client certificate for the egress proxy. The private key stays in the worker.

- `TlsWorker::launch` validates a `KeyLoad`: a private key up to 64 KiB, a certificate chain up to 1 MiB and 1 to 64 targets. Each target has a 64-hex-digit ID, an exact `https://host/` origin with no credentials, path, query or fragment, and up to 1 MiB of server roots.
- The host reads the system trust store only when a target uses `SystemAndProvided`, and passes those roots in with the key.
- `connect(target, encrypted)` refuses a target the worker was not loaded with. It sends the encrypted socket and a plaintext pair to the worker and returns the plaintext side after one status byte, or a `ConnectFailure` (deadline, handshake, certificate not presented, worker unavailable).
- The worker (`run_inherited`, `--internal-identity-tls-worker`) confines itself to 384 MiB with seccomp and serves up to 32 connections. A descriptor message for an unknown target or past that limit is dropped.
- Handshakes use rustls with the ring provider, HTTP/1.1 ALPN, no resumption and no early data, and have 10 seconds. The parent waits 12 seconds for the status byte.
- A connection counts as authenticated only when the server asked for the certificate and the worker signed with it. Otherwise the caller gets `CertificateNotPresented` and no HTTP request goes out.
- The chain's combined validity is checked at load and again before every signature, so an expired certificate stops signing without a restart.
- `tests/worker_fixture.rs` runs a real mTLS exchange through the confined worker on `identity-test-support`.
