# firemage-runtime-host-checks

Host trust checks shared by the runtime and `firemage doctor`, with no runtime or database
types, so the doctor builds without the runtime.

- `ensure_trusted_path` canonicalizes a path and requires it and every ancestor to be
  root-owned and not group or world writable. `executable` resolves a Firecracker or jailer
  binary (a bare name searches `PATH`) and applies the same rule.
- `ensure_reserved_range` refuses a jailer identity range that overlaps `/etc/passwd`,
  `/etc/group`, `/etc/subuid` or `/etc/subgid`; `reserved_range_overlaps` lists every
  overlapping entry for the doctor's report.
- `socket_path` names a managed Unix socket under the data directory, and
  `ensure_socket_path_fits` refuses a data directory too deep for Linux's 108-byte
  `sun_path`.
