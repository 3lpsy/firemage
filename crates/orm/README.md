SeaORM entity definitions for persisted Firemage resources.

- Models: users, credentials, VMs, VM runs, networks, activity, secrets, kernel aliases, files and snapshots.
- `vm_runs` records one Job execution per row (number, state, exit code, overrides JSON, disk bytes); `owner_id` is denormalized so lookups scope by owner without a join.
- Egress models: upstream proxies, reusable policies and VM policy bindings.
- JSON specifications retain typed application settings; ownership, aliases, revisions and catalog references have dedicated columns.
- `network_events` stores one monitoring row per flow minute, proxy request, tunnel, DNS exchange, drop bucket or marker; `vm_runs` carries `network_rows` and `network_bytes`.
