# Secrets

Owner-scoped named Secrets with encrypted local values or Vault KV v1/v2 sources.

Stored values retain XChaCha20-Poly1305 encryption bound to owner and name. Keep
`secrets.key` with database backups; it is created atomically with mode 0600.
Source updates increment revisions and replace the former payload transactionally.

Vault sources reference an owned provider, mount, path, string field and optional
KV v2 version. The provider owns its HTTPS connection, token Secret, namespace and
TLS trust. Source validation checks references without making a remote read.
Listings and explicit checks return metadata and status only.

`resolve_batch` captures one document snapshot for related fields. Results carry
redacted values and dependency revisions, incarnations and expiry. Retained
consumers must call `ensure_current` before reuse and while operations remain
active. The compatibility `resolve` method is for immediate consumers.

The bounded in-memory document cache defaults to 60 seconds; providers allow
0–300 seconds. Zero retains values only within the current batch. Refresh revokes
that owner's cached dependencies. External Vault changes become visible on the
next refresh or expiry. Boot-copied files and imported managed keys require their
usual restart or explicit rotation to adopt changes.

`VaultTransport` supports injected test transports. Production reads use the
selected route and host-authorized DNS, bounded HTTPS requests and no redirects.
Dependency graph edits serialize before validation; remote I/O holds no database
writer lock. Direct-mode callers enable the reserved owner only while retaining
the exclusive local engine lock.
