# mount-bench

`firemage-mount-bench`, the probe the sync benchmark drives. It runs the production mount sync engine against one benchmark root and answers JSON-line commands ([docs/internal/CI.md](../../docs/internal/CI.md), Sync benchmark).

- `--session CONFIG` loads a schema 1 config (64 KiB at most), prints a `ready` line with the probe's PIDs, capabilities and fault points, then answers one JSON reply per stdin request until `shutdown`. Requests are 64 KiB at most, replies 1 MiB.
- Modes: `local` syncs filesystem endpoints in process. `protocol` re-executes this binary as `--endpoint CONFIG INDEX` for each attachment and speaks the mount protocol over fd 3. `worker` drives the production confined mount worker (`--internal-mount-worker`) at a 2048 MiB address-space limit. `s3` syncs against an object source.
- Commands: `sync`, `start`, `background_start`, `poll`, `cancel`, `acknowledge`, `status`, `reopen`, `reconnect`, `disconnect_source`, `revoke_source`, `restore_source`, `attach`, `detach` and `shutdown`. Request IDs are 1 to 64 letters, digits, `-`, `_` or `.`, and timeouts 1 ms to one hour.
- The root must be an absolute canonical directory owned by the caller with no group or other access, holding `.firemage-benchmark` with `firemage-mount-bench-v1` and the disjoint owned directories `source`, `state` and `guest-0` onward, for 1 to 8 attachments.
- An `s3` object source must be numeric loopback HTTP on a non-default port with no credentials, path, query or fragment in the URL.
- The `benchmark-faults` feature enables the engine's named fault points, which report to an owned `fault.sock` in the root, and per-batch timing over an inherited activity socket. Faults refuse `worker` mode. Batch timing needs `local` or `protocol` and no fault.
- `firemage-bench baseline` copies this crate onto the fixed baseline engine. It requires the standalone version that matches its lock package and exactly the one `benchmark-faults` declaration, so keep both as they are.
- `tests/protocol.rs` drives the built binary through a protocol-mode session.
