VM lifecycle, assets, seed inputs, and managed guest networking.

- Persists VM definitions and observed state in SQLite; serializes operations per VM.
- Owner-scoped list/get take `Option<&str>` (`None` = every owner) for networks and egress catalog views; `read_log`, `egress_status`, `attachments`/`edit_attachments`, `firecracker_request` and `import_vm_document` serve both the server and the CLI. `dispose_host_state`/`stop_orphans` clean a host without a VM row.
- Owns Firecracker processes and verifies persisted process identity during recovery; `refresh` finalizes a dead VM as `stopped`, or as `failed` when it was still `starting` with no VMM recorded.
- Resolves reusable egress policies/proxies, applies shared changes to running VMs, and recovers interrupted updates after daemon restart.
- Resolves owner-scoped secrets for boot inputs, outbound proxy requests and OCI pulls; registry dependencies are checked on define/edit/prepare and stored VM documents contain references only.

- Defaults to jailed Firecracker with per-VM identities, cgroup v2 limits and confined assets; trusted and external modes require host policy.
- Verifies jail identity during recovery; guest disks (exit codes, outputs, file browsing) are read through `firemage-assets` at the host's `extraction_isolation` level, with a warning logged per read below `full`. A jailed launch clears the VM's cgroup before wiping its jail root, so a VMM still running keeps its socket reachable. Portable snapshots live in the configured snapshot library and include private disk copies. Uploaded snapshots require administrator trust before restore.
- Kernel catalog references use stable filenames and unique aliases. Directory files receive persisted aliases automatically; catalog changes and VM references share a lifecycle lock.

- Guest file browsing requires a stopped VM (or a finished Job run) and holds its lifecycle lock while reading the root disk; downloads use private temporary files.
- Jobs (`runs` module) clone the base and writable drives into `runs/<run>/` per start, stamp the base inputs so edits rebuild it, mirror the VM state onto the active run and finalize it with the guest exit code and disk size; Persistent VMs keep today's single live disk and are the only snapshot sources.
- Optional Web Terminal injects the embedded static helper into the seed and manages a private vsock device; `firemage_guest_bin_path` overrides the payload. Define and update refuse a trusted Web Terminal VM whose host socket path would not fit `sun_path`.
- Network monitoring (`netmon` module): `network_tap` takes the boot's effective `MonitoringSpec`, plans an nflog group, installs counted rules and starts a `firemage-netmon` session whose writer batches rows into SQLite with cap, drop, boot and stop markers; `teardown_network` stops it before removing the TAP on every stop path; `recover_captures` re-attaches after a restart; `network_events|summary|clear_network|network_pcap|network_traffic` serve the server and the CLI, and the proxy's `EgressSink` routes to the VM's capture.
