Shared data-directory engine for `firemage serve` and `firemage direct`.

- `Engine::open` is the daemon startup sequence: rustls provider, validated config, canonical `0700` data dir, exclusive `server.lock` (serve and direct exclude each other), database migrations, egress catalog migration.
- After acquiring that lock, startup marks prior open WebSocket monitoring sessions interrupted while preserving their last measured counters.
- `recover_egress`, `refresh_all` and `spawn_refresh_loop` are the daemon's reconciliation; `shutdown_signal` resolves on SIGINT/SIGTERM.
- Host privilege and tool checks live in `firemage-doctor`; this crate only uses its KVM probe.
- `summary` builds the `HostSummary` behind `GET /v1/host` and the `host` command.
- `recover_egress` also re-attaches network captures.
