Linux TAP setup, exact guest policy routing and IPv4/IPv6 firewall enforcement.

- Callers supply a routing context with the host table/priority and existing data directory. Full UUID/device/inode tags fence, repair and remove only proved owned resources.
- One TAP per VM; only exact guest `/32` and `/128` routes enter the shared table. Other destinations follow the host's existing policy rules.
- Detached bounded mutations retain the service mutex and protected boot/network-namespace flock through rollback. Doctor checks provisioning without creating or locking state.
- IPv4 and IPv6 use permanent guest/MAC neighbors; healthy recovery repairs surviving mappings. IPv6 also uses per-TAP controls. Netdev identity filters and inet guards enforce policy, marked UDP leases and quoted ICMPv6 errors before traffic opens.
- Service grants, broker paths and monitoring share atomic nft replacement. Legacy adoption requires exact saved-policy/topology proof; unexplained authority stays gated.
- Cleanup deletes exact owned routes before the TAP and shared rules last. Foreign route references preserve the drop gate and current link state, since DOWN would erase those routes, and return a cleanup error.
