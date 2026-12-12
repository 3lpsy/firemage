# identity-import

Parses, checks and normalizes managed credential keys and certificates inside a one-shot confined worker.

- `Importer::new(uid, gid)` requires a non-root worker identity. `import(&ImportRequest)` launches one `IdentityImport` worker per request (`run_inherited`, `--internal-identity-import-worker`) and returns an `ImportResponse` or the worker's error text.
- Two imports run per process at most, and a third fails with "capacity is busy". Each has 30 seconds, a 3 MiB request and response, 30 CPU seconds and 384 MiB.
- `import_material` is the parser itself and does no confinement. Production code reaches it only through the worker.
- Inputs: OpenSSH private keys (through `firemage-openssh-import`), PEM `PRIVATE KEY`, `ENCRYPTED PRIVATE KEY`, `RSA PRIVATE KEY` and `EC PRIVATE KEY` (legacy PEM encryption included), DER and PKCS#12, or a generation request for Ed25519, RSA 3072/4096 or ECDSA P-256/P-384/P-521.
- Encrypted PKCS#8 and PKCS#12 must use PBES2 with PBKDF2 over SHA-256 or stronger and AES-CBC. One derivation runs 600000 iterations at most and a whole file 1000000. The importer reads every PKCS#12 bag before OpenSSL sees it: exactly one key, 1 to 32 certificates and a SHA-2 MAC. Legacy PBE stays disabled.
- Purposes: OpenSSH keys never serve HTTPS, and PKCS#12 serves only HTTPS. SSH RSA keys are 2048 to 4096 bits, HTTPS RSA keys up to 8192. P-521 is refused for HTTPS. Private components must match their public key.
- SSH certificates must be user certificates with no critical options, no SHA-1 signature and 128 principals at most. Git signing keys carry no certificate.
- HTTPS chains run leaf to issuer with 32 certificates at most. The leaf is not a CA and permits digital signatures and client authentication. Each issuer signs the next and its constraints allow the path. An unknown critical extension is refused.
- An HTTPS key without a certificate needs a generation request and comes back with a CSR. Manual unlock requires a key encrypted with a nonempty passphrase.
- Output keys are canonical OpenSSH for SSH and Git, or PKCS#8 PEM for HTTPS, at most 64 KiB, with SHA-256 fingerprints and a SubjectPublicKeyInfo digest. Keys and passphrases are zeroized on drop.
