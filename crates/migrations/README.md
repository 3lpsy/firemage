Ordered SeaORM schema migrations for existing and new databases.

- Core tables: users, credentials, VMs, VM runs, networks, activity, secrets, kernel aliases, files and snapshots.
- Egress tables: upstream proxies, policies, policy-to-proxy references and VM policy bindings. Composite foreign keys protect ownership and references.
- Mount and service tables: mounts, attachments, grants, credential providers, service maps and service events.
- Monitoring tables: network events and cumulative capture totals. Later migrations add WebSocket identity, effective run monitoring and run totals without discarding history.
- Hardware tables: enrolled devices, revisioned VM grants, exact USB ownership journals and metadata events. Legacy service names migrate to `usbmuxd`, and the combined `usb` backend becomes the device, endpoint and event access method, without replacing grants or IDs.
- Shipped migrations stay unchanged. Data conversions preserve VM kinds, stable network references and per-rule proxy routes; runtime and queries handle legacy catalog and monitoring backfills.
