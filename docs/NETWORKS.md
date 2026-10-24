# Networks

A network gives each VM a static address, one routed TAP and a traffic policy.
Each VM gets its own TAP, including when several VMs share a network.
IPv4-only, IPv6-only and dual-stack definitions use the same network resource.

## Definition

| Field | Meaning |
| --- | --- |
| `name` | Unique per owner; attached VMs retain the network's stable ID through renames |
| `subnet`, `gateway` | Optional complete IPv4 pair; prefix 30 or shorter, usable gateway in the pool |
| `subnet6`, `gateway6` | Optional complete IPv6 pair; native global or unique-local unicast pool, prefix 126 or shorter |
| `policy` | One of the modes below |

Supply at least one complete pair. A VM attachment needs `address` for an
IPv4 network, `address6` for an IPv6 network, both for a dual-stack network,
and one unicast `mac`. The network editor derives its family selector from
these fields; there is no separate VM family setting.

```toml
name = "build"
subnet = "10.77.2.0/24"
gateway = "10.77.2.1"
subnet6 = "fd77:2::/64"
gateway6 = "fd77:2::1"

[policy]
mode = "firemage-only"
```

```toml
[network]
network = "build"                 # address, address6 and mac assigned
```

```toml
[network]
network = "build"
address = "10.77.2.2"
address6 = "fd77:2::2"
mac = "02:fc:00:00:02:02"
```

Omitted addresses and MAC are assigned when the VM is defined. Explicit
values are used exactly. The stored definition keeps the assigned values, so
they survive restarts, and `vm get` and exports show them. An edit or manifest
re-apply that omits them keeps the stored ones; moving to another network
assigns new addresses and keeps the MAC. Duplicates, and new imports that do not
keep the document's address, get fresh values. Snapshots restore only into a VM with the same addresses and MAC, so
give a different target VM the snapshot's values explicitly.

`firemage network suggest NAME` returns all required guest addresses and one
MAC without reserving them. Assignment skips assigned host addresses, other
guests, gateways, host-only targets and the pool's zero address. IPv4 also
reserves its broadcast address; IPv6 has no broadcast reservation. Pools and
gateways may be reused, but guest identities are unique on the host. Generated
MACs are locally administered unicast (`02:` and 40 random bits). Scoped,
link-local, multicast, mapped IPv4 and transition addresses are not managed
IPv6 identities.

## Policy modes

| Mode | Guest can reach |
| --- | --- |
| `isolated` | No baseline network traffic |
| `host-only` | The exact configured `address` and/or `address6` host endpoint, on any port |
| `firemage-only` | Attached HTTP and SOCKS5 listeners, active SOCKS UDP relays, and TCP/Unix tunnel gateway ports |
| `unrestricted` | Native unicast destinations the host can route |

Explicit service-map connections and host-authorized hardware brokers can
add their narrow paths under any policy, including `isolated`. Remove the
attachment to revoke that access. A host-only target must be assigned to the
host or be the managed gateway. Omitting one family's host target grants
that family no baseline traffic.

Rules filter both TAP directions before host routing and require Linux 5.16
or later. Every family pins the guest address and MAC. IPv6 also rejects
router advertisements, neighbor discovery, redirects, multicast applications
and routing headers. Necessary ICMPv6 errors pass only when conntrack's quoted
flow matches that VM and its current policy or service lease. Tightening a
policy affects established traffic.

A Firemage-only guest can reach IPv4 or IPv6 destinations through the host
proxy regardless of its own family. HTTPS interception, credential injection
and request monitoring are described in [Egress](EGRESS.md).

## Guest setup and host routing

A network is an allocation pool, not a shared Ethernet segment. Each IPv6 TAP
uses gateway and guest `/128` routes with permanent neighbor entries. Guests
do not discover other VMs or learn routers with RA/SLAAC. Firemage changes
only its own TAP and per-interface IPv6 controls. The operator supplies host
forwarding, external routes, DNS and any NAT. Firemage adds no bridge, DHCP,
NAT64, NAT66 or host DNS service.

Guest DNS is separate from proxy destination DNS. Firemage does not provide a
general guest resolver or bypass network policy for DNS packets. HTTP and SOCKS
clients can send destination names to the gateway; [connection DNS settings](EGRESS.md#connections-and-dns)
determine where those names resolve. Applications sending their own DNS queries
need an authorized network path, such as an explicit SOCKS UDP rule.

Host routes use a dedicated table, default `61822`, containing only exact guest
`/32` and `/128` destinations. A selector-free rule at priority `100` follows
Linux's local lookup and precedes typical policy routing. All other destinations
fall through to the host's existing routing rules, including VPN routes used by
the egress proxy. Firemage does not detect or configure a VPN.

`network_route_table` and `network_rule_priority` are host settings, documented
in [Configuration](CONFIG.md#networking). They are configurable because those
numbers are application defaults, not host reservations. A foreign table, rule
or exact guest route is a conflict; Firemage preserves it and reports the
priority/table that needs attention. Changing the tuple requires stopping all
managed VMs before restarting Firemage. Direct mode retains the same settings.

Firemage records installation and VM ownership on its network resources and
checks that ownership before changing them. A suspended or failed network keeps
a drop gate and unreachable guest routes until repair or Stop succeeds. Foreign
routes or interfaces are preserved and can block cleanup; resolve the reported
conflict before deleting or disposing the VM. Preserve the data directory while
its VMMs survive, because it identifies the installation that owns those resources.

### Coordination lock and upgrade

Root provisions `/run/firemage-network` as root-owned `0755` and creates a
root-owned `0600` file named `lock.<boot-uuid>.<netns-device>.<netns-inode>`.
The file is retained for the lifetime of that boot/namespace. Doctor reports its
exact path without creating or locking it. Every mutation rechecks the retained
file, namespace and protected ancestors; symlinks, hardlinks or substitution fail.

A capability-based process still needs effective `CAP_NET_ADMIN`. Before it runs,
an administrator must provision the same namespace's lock file as
`root:<trusted-network-group>` with mode `0660`, inside that protected directory.
The process must belong to that group; the group cannot write the directory.
Use the exact namespace path reported by Doctor. Do not unlink a lock file or
change its group/mode while Firemage instances use it. Offline and externally
managed networking do not require this lock.

Before upgrading from a build without routing ownership tags, stop managed VMs
normally, including mount synchronization, then install and run Doctor. Recovery
can adopt a legacy VM only when its process, NIC, addresses, MAC, firewall and
routes match its saved configuration. Unproven service or broker grants, and
older snapshot restores without recorded gateway-MAC provenance, require a
normal Stop. Read the diagnostic before retrying; a matching TAP name alone
does not prove ownership.

If you installed a temporary early routing rule, check its exact priority and
table. A collision blocks startup without removing the foreign rule. Stop affected
VMs before removing a confirmed workaround. Preserve VPN rules and unrelated
firewall tables.

Managed OCI boot seeds the static guest helper whenever IPv6 is enabled,
even without mounts or a terminal. It configures both requested families
through netlink before the workload starts. IPv6 setup failure stops boot
with a diagnostic. Minimal images do not need a full `iproute2` package.
`gateway.firemage.internal` resolves through an owned `/etc/hosts` entry to
the primary gateway, IPv4 on dual-stack and IPv6 on IPv6-only.

BYO images can invoke `/firemage/input/firemage/network.sh` as root after
mounting the seed. For a manual IPv6 setup, apply the guest `/128` address,
an on-link gateway `/128` route, a default route through that gateway and a
permanent neighbor using the actual TAP MAC from the seeded
`firemage/network.json`. Disable RA, autoconfiguration, redirects, temporary
addresses and DAD on that interface before bringing it up. The old kernel
`ip=` bootstrap covers IPv4 only. See [Guest agent](GUEST_AGENT.md) and
[Kernels](KERNELS.md).

Native Firecracker MMDS requires IPv4. IPv4-only and dual-stack guests retain
metadata boot, updates and snapshot reseeding. IPv6-only definitions with
native metadata are rejected; use a dual-stack network for metadata.

## CLI and live changes

```sh
firemage network create --name build --subnet 10.77.2.0/24 --gateway 10.77.2.1 --policy firemage-only
firemage network create --name build6 --subnet6 fd77:2::/64 --gateway6 fd77:2::1 --policy firemage-only
firemage network create --name cache6 --subnet6 fd77:3::/64 --gateway6 fd77:3::1 --policy host-only --host-address6 fd77:3::1
firemage network suggest build6
firemage network list
firemage network traffic build6 --since 0
```

`--file NETWORK.toml` accepts the same fields. `--replace` updates the named
network. Renames and access-policy edits apply to running VMs without changing
TAPs, addresses or permanent neighbors. Remove attached egress policies before
leaving Firemage-only mode. An incomplete update blocks traffic in both
families until Refresh repairs it or the VM stops.

Changing families, pools or gateways requires detaching every VM first.
Changing a VM attachment, its addresses or MAC requires a restart. Generated
proxy environment and hosts entries are boot configuration. The same rules
apply in [direct mode](DIRECT.md).
