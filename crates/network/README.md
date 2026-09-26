Linux TAP creation and nftables guest policy enforcement.

- Filters TAP ingress and egress before host routing; blocks spoofed source IP/MAC and IPv6.
- Policies cover isolation, one host address, Firemage-only TCP listeners, or unrestricted IPv4.
- Installs firewall rules before bringing the interface up; cleanup brings it down before removing rules.
- Assigns managed TAP ownership to the jailed VM's dedicated UID; networking policy remains independent of host isolation mode.
- `rules_monitored` with `MonitorRules` adds `counter comment "<label>"` to every rule and a rate-limited `log group` (nflog) rule per chain for monitored VMs; `counters` reads `nft -j` back keyed by label. Plain rules stay byte-identical.
