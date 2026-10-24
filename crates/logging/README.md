Tracing setup for every process the `firemage` binary becomes: the server, CLI verbs and sandboxed workers. Native only.

- `init(Profile)` installs stderr logging and the panic hook; `attach_file` adds the optional log file, validated and opened `0600` without following links, and reopened after logrotate renames it. `report_fatal` prints `Error: <chain>` whatever the filter says.
- `RUST_LOG` layers on the profile default: `serve` at info, other verbs at warn. Dependencies that log signed requests, payloads or SQL bound values stay capped at warn regardless.
- Every sink scrubs events through `firemage-redact` and indents continuation lines, so stderr never starts a line with `{`.
- Worker side: `run_worker` and `FIREMAGE_WORKER_LOG`. Parent side: `spawn_relayed` and `StderrRelay` relay a worker's stderr into the parent's log with a line cap, a byte-weighted rate limit and an exit report carrying the last lines.
- `Dedup` keeps retry loops to one line per change. `describe_exit` names the signal behind bwrap's 128+N exit codes. `last_lines` and `file_tail` give scrubbed diagnostics tails.
- Feature `capture`: a thread-local subscriber for tests that check what is logged and at which level.
