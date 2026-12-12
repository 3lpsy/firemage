# firemage-wire-vm-log

Wire types of the per-VM event log: the record, its level and source, the query with its
validation and matching, the page and the VM id the store keys on. Native and WebAssembly.

Callers: `firemage-vm-log` (the store), `firemage-vm-log-layer` (the tracing layer),
`firemage-server-vm-logs` (the API) and the web UI. `docs/internal/VM_LOGS.md` describes the
feature.
