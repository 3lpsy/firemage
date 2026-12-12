# firemage-guest-network

The guest helper's `--network-setup FILE` mode: static guest addressing over rtnetlink, Linux only.

- `config.rs` reads the host's bounded `NetworkSetup` JSON without following symlinks and validates it before any change.
- `run.rs` requires guest root, takes the link down, clears it, adds each address, gateway route, neighbor and default route, brings the link up and writes the gateway into `/etc/hosts`.
- `sysctl.rs` requires IPv6 enabled on `eth0` when the setup has an IPv6 address, then turns off router advertisements, autoconfiguration, redirects, temporary addresses and DAD.
- `netlink/` sends each rtnetlink request with an acknowledgement; clearing removes the link's previous addresses and main-table routes except link-local ones.
