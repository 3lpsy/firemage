Owner-scoped SeaORM queries and database transactions.

- Stores users, credentials, VMs, networks, secrets, kernels, files, snapshots and reusable egress catalogs.
- Policy and proxy edits use optimistic revisions; owner checks reject cross-owner dependencies. A transactional policy-to-proxy index deduplicates references across HTTP rules and TCP tunnels for deletion protection and live updates.
- VM creation, edits and live policy assignment update catalog bindings in the same transaction as the VM specification.
- Foreign keys protect referenced catalogs in every VM state; VM deletion removes its binding.
- Job runs (`vm_runs`) are looked up by owner and VM, numbered per VM, and deleted individually or per VM. `expired_runs` lists finished runs beyond a Job's `keep_latest`; `delete_run_records` removes one run with its monitoring rows in one transaction. Effective monitoring is recorded at insertion and live edits; startup backfills older runs before admitting VM-default changes.
- `ensure_direct_owner` creates the fixed, disabled, non-admin owner row that `firemage direct` uses; `activity_entries` projects the activity log for both frontends.
- `vms_by_name` (every row sharing an owner's VM name) and `network_owner` (who holds a network name, across accounts) back manifest preflight.
- `network_events` (integer keyed, owner-scoped) lists newest first with a keyset cursor and filters, aggregates summaries and per-network traffic, inserts in 500-row chunks and clears per run, per VM or globally; `set_run_network_totals` records a run's rows and pcap bytes.
- Mount grants authorize read/write directions. VM specs are the authority for attachments; a transactional reference index protects deletion. Mounts and credential providers use owner checks and optimistic revisions.
- WebSocket monitoring updates one owner/VM/run-scoped session row monotonically; protocol filters include denied upgrades, and cumulative updates do not inflate summaries.
- Service maps reserve listeners globally and update map definitions with VM bindings transactionally. Referenced TLS secrets cannot be deleted; metadata pages remain owner-scoped.
- Hardware queries enforce owner visibility, revisioned grants, exact access methods and stable service endpoints. Raw USB journals require a current raw grant and reserve one physical identity; failed recovery retains its record. Host authority is supplied by runtime.
- Asset source Secret references block deletion. Git TOFU enrollment serializes first use; explicit trust reset commits with source/cache replacement, preserving the old pin on failure.
