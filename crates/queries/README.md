Owner-scoped SeaORM queries and database transactions.

- Stores users, credentials, VMs, networks, secrets, kernels, files, snapshots and reusable egress catalogs.
- Policy and proxy edits use optimistic revisions; owner checks reject cross-owner dependencies.
- VM creation, edits and live policy assignment update catalog bindings in the same transaction as the VM specification.
- Foreign keys protect referenced catalogs in every VM state; VM deletion removes its binding.
- Job runs (`vm_runs`) are looked up by owner and VM, numbered per VM, and deleted individually or per VM.
- `ensure_direct_owner` creates the fixed, disabled, non-admin owner row that `firemage direct` uses; `activity_entries` projects the activity log for both frontends.
- `vms_by_name` (every row sharing an owner's VM name) and `network_owner` (who holds a network name, across accounts) back manifest preflight.
- `network_events` (integer keyed, owner-scoped) lists newest first with a keyset cursor and filters, aggregates summaries and per-network traffic, inserts in 500-row chunks and clears per run, per VM or globally; `set_run_network_totals` records a run's rows and pcap bytes.
