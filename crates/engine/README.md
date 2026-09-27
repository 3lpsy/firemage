Shared data-directory engine for `firemage serve` and `firemage direct`.

- `Engine::open` is the daemon startup sequence: rustls provider, validated config, canonical `0700` data dir, exclusive `server.lock` (serve and direct exclude each other), database migrations, egress catalog migration.
- `recover_egress`, `refresh_all` and `spawn_refresh_loop` are the daemon's reconciliation; `shutdown_signal` resolves on SIGINT/SIGTERM.
- `preflight::report(config, Scope)` checks host privileges and tools (KVM, VMM executables, `mkfs.ext4`/`debugfs`, bubblewrap and the extraction level, root, jailer identities, cgroup v2, `CAP_NET_ADMIN`, local roots) without touching VM state; `Scope::from_specs` derives what a set of VMs needs.
- `summary` builds the `HostSummary` behind `GET /v1/host` and the `host` command.
- `Scope.monitoring` (any VM with monitoring on) turns the `net-raw`, `nflog` and `nft-log-group` probes from warnings into failures; `recover_egress` also re-attaches network captures.
