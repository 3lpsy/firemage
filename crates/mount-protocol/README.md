# firemage-mount-protocol

Bounded streaming file protocol shared by host workers and guest mount services.

- Identity, epoch, ordered request IDs and negotiated caps bind each confined session. New clients require v2; the server retains conservative v1 replies for older clients.
- Typed Changed and DirectoryNotEmpty replies keep completed v2 transactions aligned. Truncated frames, malformed ACKs and local transfer failures poison the stream.
- Complete scans carry bounded work credit, skipped paths and visible directories containing ignored children. Incomplete scans publish no candidate state.
- BeginSync captures the run, generation, operation and optional flush token; ReportCommitted follows durable coordinator settlement. Callers verify authorization before serving either hook.
- Caller budgets stay absolute; retained server passes count cumulative RPC work and complete reply flushes, excluding idle between requests. Socket polling preserves partial frames.
- Managed control uses privileged vsock port 1021. The legacy standalone service uses port 1025 and per-stream workload barriers.
