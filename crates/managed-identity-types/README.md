# managed-identity-types

Shared definitions and validation for managed credentials, server trust and VM credential grants. `firemage-wire` re-exports them, so the web UI runs the same checks in WebAssembly.

- Requests: `IdentityImport` (upload, named secret or generated key), `IdentityRotate`, `IdentityUpdate`, `IdentityCertificateUpdate`, `IdentityUnlock`, `IdentityLock`, `IdentityCheck`, `TrustInput`, `TrustUpdate` and `IdentityBindingsUpdate`. Every request type rejects unknown fields.
- Responses: `ManagedIdentity` with its active `IdentityRevision`, `ServerTrust`, `VmIdentityBindings`, `IdentityUsage`, `IdentityImportPreview`, `IdentityCheckResult` and the `IdentityEvent` activity row.
- A purpose is `ssh_auth`, `git_signing` or `https_client`. A binding's `ssh` policy is required for SSH authentication and refused for the others. `configure_git` needs a Git signing credential.
- Aliases are 1 to 64 lowercase letters, digits or hyphens and must not parse as a UUID. The binding alias `config` is reserved. IDs are UUIDs, and server endpoints must be canonical, wildcard-free and on a nonzero port.
- Generated keys require managed unlock. Unlocks name 1 to 128 VMs with an optional lifetime of 60 to 86400 seconds. Passphrases are 1024 bytes at most, with no NUL byte.
- An SSH trust names its route with `connection` or `upstream_proxy_id`, never both.
- Size limits are shared constants: `MAX_IMPORT_BYTES` (1 MiB), `MAX_PRIVATE_BYTES` (64 KiB), `MAX_INTERNAL_MATERIAL_BYTES` and `MAX_CERTIFICATES`.
- Private keys and passphrases are `firemage-redact` secrets and are zeroized when their request drops.
- `CredentialPins` holds what a manifest preflight saw, the fingerprint of each identity and the generation of each trust, and binding publication checks them atomically.
