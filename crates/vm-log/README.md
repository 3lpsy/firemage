# firemage-vm-log

The on-disk store behind VM Logs: one directory of JSON-lines segments per VM under
`<data_dir>/vm-logs/`, rotated to a cap (128 MB by default), read with filters and cursors,
cleared, and purged when the VM is deleted. It implements `VmLogSink`, so the tracing layer in
`firemage-vm-log-layer` writes into it, and it broadcasts each record for live tails.

Callers: `firemage-runtime` (owns the store, purges on delete), `firemage-server` (attaches it
at startup and prunes orphans) and `firemage-server-vm-logs` (the API).
