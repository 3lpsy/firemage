# firemage-vm-log-layer

The tracing layer that copies every event tied to a VM into that VM's log, and the `vm_span!`
macro subsystems use to tie their work to a VM.

An event is tied to a VM when it, or a span it runs in, carries `vm = <VM id>`. The layer
writes to a `VmLogSink`; the server attaches the store (`firemage-vm-log`) with `attach`, and
`firemage-logging` installs the layer in every process. `docs/internal/VM_LOGS.md` describes
the field conventions.
