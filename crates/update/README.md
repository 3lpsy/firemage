# firemage-update

Verifies signed release manifests and validates updater URLs and artifact identities.
The manifest signature covers the exact JSON bytes. Artifact sizes and SHA-256 hashes
are trusted only after Ed25519 verification.

`release-public-key.pem` holds the public Ed25519 release verification key.
Host overrides accept Ed25519 public-key PEM or base64-encoded 32-byte keys.
Release publication requires the signing key to match the embedded public key.
