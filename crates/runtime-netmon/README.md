# firemage-runtime-netmon

The runtime half of per-VM network monitoring: each VM's capture, its SQLite history and pcap
ring, and the TAP teardown every stop path funnels through. `firemage-netmon` holds the
kernel-facing sessions; this crate owns what the runtime keeps around them.

- `Netmon` is a borrowed view over a `NetmonHost` (the runtime) and the `Captures` table the
  runtime owns. `Runtime::netmon()` hands one out. The server, CLI and engine reach the read
  and clear API (`network_events`, `network_summary`, `clear_network`, `network_pcap`,
  `network_traffic`) and recovery and shutdown through it.
- `NetmonHost` is `Core + Vms + Networks + Egress` from `firemage-runtime-host`, blanket
  implemented for every `Clone` host. Detached work, a capture drain or the writer task, takes
  an owned host.
- `RuntimeSink` routes proxy and tunnel outcomes into the VM's capture. `CaptureActive` refuses
  a clear while history is still being written.
- Every read resolves the VM under its owner first, so another owner's id is "not found".
- Lock order: the runtime's VM and network locks, then `network-history`, which excludes clears
  from capture transitions.

Tests run against `firemage-runtime-test-support`'s `TestHost`. The `capture-fixture` feature
adds `Netmon::register_detached`, a capture without kernel sockets, for the runtime's tests of
run finalization.
