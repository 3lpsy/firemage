# identity-trust

Server trust for managed credentials: validates SSH host keys and TLS CA certificates, and probes live SSH servers.

- `validate_trust(configuration, bytes)` takes up to 1 MiB and returns canonical material, SHA-256 fingerprints and, for SSH, the `TrustedHostKey` list a grant's `Policy` uses.
- SSH material is public keys or `known_hosts` lines for exactly the configured endpoint (`host`, or `[host]:port` off port 22). Hashed hostnames are accepted. Wildcards, other hosts and every marker but `@cert-authority` are refused.
- SSH keys must be Ed25519, ECDSA or RSA of 2048 to 4096 bits, with 32 keys or CAs at most. Duplicates collapse. An empty list is valid only in TOFU mode.
- TLS material is 1 to 32 PEM or DER CA certificates with the CA flag, certificate signing in any key usage, and no critical extension beyond basic constraints, key usage, name constraints and subject alternative names. Empty material is valid only with `SystemAndProvided` roots.
- `probe_host_key` completes a signed key exchange and returns the server's raw host key, for enrollment. `probe_trusted_host` checks the server against a `Policy`. `probe_host_capability` also reports whether the server negotiates host-bound authentication.
- Probes never authenticate a user or open a channel. Eight run per process at most, and a ninth fails with a retry message.
- Callers are the runtime's managed identities and credential loading, manifest apply, file-asset trust and Git asset fetches.
- `tests/it/capability.rs` runs against a real `sshd`. `tests/it/host_certificates.rs` uses an in-process `russh` server.
