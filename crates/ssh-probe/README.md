# SSH server probe

This crate verifies an SSH server's signed key exchange and reads authenticated
extension information. It closes the stream after the observation. It does not
send a service request, user authentication, session channel, or private credential.
The caller supplies the endpoint trust policy and the connection limit.

The transport deadline is ten seconds. The optional extension deadline is one
second. An idle extension timeout returns no observation; malformed, truncated,
unauthenticated, or partially received packets return an error. Host-bound support
requires exactly one `publickey-hostbound@openssh.com` value containing `0`.
Unknown extension values remain binary data.

Packets are limited to 256 KiB, host key blobs to 16 KiB, identification lines to
255 bytes, and pre-identification text to 8 KiB. Algorithm lists are limited to
16 KiB and 256 names. Group exchange accepts 2048 through 8192 bits. OpenSSL DH
checks and operations run with four owned blocking-task permits, retained even
when the calling future is canceled. Strict key exchange requires KEXINIT first
and resets inbound sequence numbers at NEWKEYS.

## Algorithms and dependencies

The default algorithm preferences match the previous russh 0.63.3 probe. Both
cipher directions are negotiated independently. AEAD ciphers do not require a
separate MAC. Only inbound encryption is instantiated because the probe sends no
encrypted messages.

| Operation | Algorithms | Implementation |
|---|---|---|
| Key exchange | ML-KEM-768 with X25519; both Curve25519 names | RustCrypto `ml-kem`, ring X25519 |
| Key exchange | DH group exchange SHA-256; groups 14 through 18 with SHA-256 or SHA-512 | OpenSSL DH and RFC 3526 primes |
| Host signatures | Ed25519; ECDSA P-256, P-384, P-521; RSA SHA-512, SHA-256 | upstream `ssh-key` |
| Legacy host signatures | explicitly negotiated `ssh-rsa` SHA-1 | RustCrypto `rsa`, `sha1` |
| Packet encryption | OpenSSH ChaCha20-Poly1305; AES-256-GCM | ring |
| Packet encryption | AES-256/192/128-CTR | OpenSSL |
| Packet MAC | HMAC SHA-512/256, encrypt-then-MAC and original modes | ring |
| Compression | none | no compression state |

Host certificate algorithms are advertised when the caller has a CA policy.
The raw certificate stays in the exchange transcript. The contained key verifies
the exchange signature, then the caller validates CA, principal, validity and
other certificate constraints. A raw host-key policy never silently accepts a
certificate. Signature names must match the negotiated host algorithm, including
the RSA certificate hash variants.

The glue code owns wire framing, negotiation and the short exchange sequence.
Cryptographic algorithms remain upstream dependencies. Decrypted shared secrets,
derived key buffers and secret-bearing transcripts use `Zeroizing`; OpenSSL owns
and destroys its DH private keys, and `ml-kem` enables its zeroization feature.

## Sources and validation

The interoperability baseline and algorithm preferences come from
[russh 0.63.3](https://github.com/Eugeny/russh/tree/f33baf439be8c59c49cb6cb2ae5976c579495bdf/russh).
See `NOTICE` and `LICENSE-APACHE` for source attribution. The protocol modules are
limited to server probing; they do not contain the SSH client's authentication,
channel, forwarding, rekey or server implementation.

Wire behavior follows RFC 4253, RFC 4419, RFC 5647, RFC 8308, RFC 8731, and the
OpenSSH protocol documents for strict exchange, ChaCha20-Poly1305 and host-bound
authentication. Registry russh remains a test dependency. Tests force every
supported exchange, cipher, MAC and host signature, check strict and non-strict
sequences, and reject tampered authenticated packets. The identity-trust suite
checks pinned keys, host certificates and native OpenSSH capability negotiation.
