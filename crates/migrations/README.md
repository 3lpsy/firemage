Ordered SeaORM schema migrations for existing and new databases.

- Tables: users, credentials, VMs, VM runs, networks, activity, secrets, kernel aliases, files, snapshots, upstream proxies, egress policies and VM policy bindings.
- VM specs gain an explicit `kind` (`persistent` or `job`) from the legacy `workload.mode`, else managed OCI images become Jobs; `workload.mode` is removed.
- Each new table has its own migration; shipped migrations remain unchanged.
- Egress aliases are unique per owner; composite foreign keys enforce matching owners and protect referenced resources.
- Legacy inline egress specifications migrate through the runtime before egress recovery.
- Network VM references migrate from owned names to stable UUIDs; network names stay globally unique.
- m019 adds `network_events` with its scope and time indexes; m020 adds `network_rows`/`network_bytes` to `vm_runs` (existing runs read as zero).
