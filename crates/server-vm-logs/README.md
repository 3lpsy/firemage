# firemage-server-vm-logs

HTTP handlers for VM Logs: a filtered page, the filter bar's counts, an NDJSON export, a
server-sent-events tail and clear. Reads need the VM's visibility (owner or administrator);
clear needs an administrator, is recorded in activity and logs itself into the cleared log.

The server supplies the authenticated identity and the runtime, whose `vm_logs()` store
(`firemage-vm-log`) holds the records. `docs/internal/VM_LOGS.md` describes the API.
