# firemage-mount-types

Shared definitions and validation for synchronized mounts.

- Sources include local directories, remote CLI endpoints, AWS S3, and Garage prefixes.
- Relative paths preserve filename bytes through canonical hex serialization.
- Entries carry verified-content digests, safe link topology, modes, timestamps, and bounded user attributes.
- Symlink validation resolves composed links and rejects loops and root escapes.
- Host identity grants and secret values remain outside these portable definitions.
