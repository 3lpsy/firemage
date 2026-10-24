# Catalog files

Confined filesystem operations shared by kernel and uploaded-file catalogs.

- Opens every directory component without following symlinks and anchors operations to an open descriptor.
- Rejects filename traversal, symbolic links, hard links and non-regular files.
- Applies caller-provided size bounds; temporary files publish atomically without overwriting existing files, or replace an existing file in place by atomic rename.
- Streams HTTPS downloads with per-hop DNS pinning, size limits, optional SHA-256 verification and a 300-second deadline. The caller's `PublicResolver` vets every hop: public addresses, or private ones for allowlisted hosts.
- Contains no authorization or database logic. Catalog callers enforce ownership and reference locks.
- Routed downloads retain destination checks on every redirect and send pinned destinations through the selected upstream proxy. Authenticated downloads use `asset-http` to bind headers, Basic credentials and SigV4 to the original origin; each redirected request is signed separately.
