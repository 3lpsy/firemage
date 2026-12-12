# firemage-runtime-svcmap

One service map's live session: the broker its `svcmap-worker` asks for connections, the TCP and
UDP relays to the guest, the route targets and the connection events.

- `Session` implements `firemage_svcmap_worker::Broker`. Each connection rechecks the map
  generation and revision, the target VM's run, process identity and suspension, and that the
  VM still binds the route, before the host grant is taken.
- `PendingGrant` keeps a connection's source port reserved until its host grant is revoked,
  also when the connection is cancelled.
- `replace_targets`, `revoke_vm` and `revoke` cancel the connections of a removed target, a
  stopped VM or the whole map.
- `udp::spawn` relays a UDP listener's associations within the map's per-second byte limit.
- Connection events go to the database through `spawn_event_writer` and `flush_events`.

`Services` is the runtime's table of sessions. The runtime builds each `Session` when it
reconciles a map and drives it on VM start, stop and edit; that composition stays in
`firemage-runtime`. This crate needs no runtime host: a session holds its own database handle.
