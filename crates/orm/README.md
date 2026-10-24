SeaORM entity definitions for persisted Firemage resources.

- Core models: users, credentials, VMs, VM runs, networks, activity, secrets, kernel aliases, files and snapshots.
- Egress models: upstream proxies, reusable policies, policy-to-proxy references and VM policy bindings.
- Mount and service models: mounts, attachments, grants, credential providers, service maps and service events.
- Monitoring models: network events, cumulative capture totals and run totals. Nullable session IDs identify WebSocket rows that update in place.
- Hardware models: enrolled devices with their access method, VM grants with stable service endpoints, raw USB ownership journals and optional event metadata.
- JSON specifications retain typed settings; ownership, aliases, revisions and references have dedicated columns. Queries enforce authorization; migrations define database constraints.
