Password hashing and bearer-token authentication for the native server.

- Argon2 hashes use a fresh random salt; new passwords must contain 12–1024 bytes.
- Tokens contain 32 random bytes with a caller-selected kind prefix; the database stores their SHA-256 hashes.
- Authentication returns the enabled user and unexpired credential through `firemage-queries`.
- Callers enforce administrator privileges, resource ownership and browser CSRF protection.
