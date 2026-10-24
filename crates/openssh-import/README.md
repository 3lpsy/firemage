# OpenSSH private-key import

This crate accepts binary `openssh-key-v1` containers and normalizes positive
ECDSA mpints to the fixed widths expected by upstream `ssh-key` 0.6.7. It retains
the exact-width zero padding produced by that library's encoder.

The adapter bounds input and bcrypt work, delegates encryption and authenticated
tag verification to upstream `ssh-key`/`ssh-cipher`, and validates the original
block alignment, check integers, comment framing and padding before rewriting.
Upstream key decoding validates the resulting container and its public key.
Decrypted buffers, scalar copies and rewritten containers use `Zeroizing`.
The identity importer still validates private components and certificates.

The format reference is OpenSSH's [PROTOCOL.key](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.key).
Upstream [`ssh-key` 0.6.7](https://github.com/RustCrypto/SSH/tree/6ae2c0850c0febb485fa53678cd622aa0e5f3db5/ssh-key)'s
`PrivateKey::decode_privatekey_comment_pair` and `EcdsaPrivateKey::decode` define
compatibility expectations. This crate contains a newly authored
the import adapter; cryptography, key types and signatures remain dependencies.
