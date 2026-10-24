Credential-controlled Unix stream connections for host-authorized egress tunnels.

- Host configuration grants exact socket paths to explicit owner UUIDs. `authorize` creates a non-serializable resolved grant; portable policies contain only its name.
- A one-shot internal helper drops to the configured non-root UID/GID, clears capabilities, and returns one validated connected descriptor over private bounded IPC.
- Resolution rejects symlinks and writable ancestors, pins the socket inode, and verifies its owner and `SO_PEERCRED` before guest bytes can flow. Each connection resolves afresh.
- Without `peer_uid` the parent decides the peer from its own `inspect` of the path (`decide`): the socket owner behind root- or owner-owned directories, never the connector uid or a `ReservedPeers` identity. A verified peer is pinned in memory to the socket inode; the connector's reply is diagnostic only.
- Callers see generic errors; `last_failure` keeps the detailed reason for administrators. `observe_endpoint` and `accepted_peer` inspect without connecting or pinning.
- Setup has a ten-second deadline and a shared 32-helper limit. Tracked callers pass cancellation and await cleanup through process reaping. The existing egress manager owns the subsequent relay and revocation.
- Linux AF_UNIX streams only. No ancillary descriptors, guest Unix credentials, device filtering, or datagram protocols cross the relay.
