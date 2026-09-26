# Networks

A network gives VMs an IPv4 subnet on the host with a policy that decides what leaves the guest.

## Definition

| Field | Meaning |
| --- | --- |
| `name` | Unique per owner; VM definitions reference the network's stable id, so renames keep attachments |
| `subnet` | IPv4 CIDR, prefix length 30 or shorter (`10.77.2.0/29`) |
| `gateway` | A usable address in the subnet; the host side of every TAP |
| `policy` | One of the four modes below |

Each VM attaches with `network = { network = "build", address = "10.77.2.2", mac = "02:fc:00:00:02:02" }`: an explicit address in the subnet and a unicast MAC. `firemage network suggest NAME` returns a free pair. Firemage adds the guest kernel's IP arguments at boot, so the kernel must support that setup (see [Kernels](KERNELS.md)). IPv6 is dropped by every policy. Shared bridges, DHCP and supplied TAP devices are not implemented.

## Policy modes

| Mode | Guest can reach | Pick it when |
| --- | --- | --- |
| `isolated` (default) | Nothing; every guest packet is dropped at the TAP | The workload needs no network, for example an offline build with vendored dependencies |
| `host-only` | One configured address (`--host-address`) on any port and protocol; nothing else | The guest needs one service the host provides, such as a cache or a local registry |
| `firemage-only` | Only the gateway's egress listeners: the HTTP proxy port and TCP tunnel ports of the VM's [egress policy](EGRESS.md) | The guest needs the Internet or private services under explicit allow rules with credential injection and monitoring |
| `unrestricted` | Any IPv4 destination the host can route; Firemage configures no forwarding, NAT or DNS | Trusted workloads on a host you already route for |

Rules filter both TAP ingress and egress with nftables and need Linux 5.16 or later. Spoofed source MACs are dropped in every mode. `isolated` still lets the Firecracker metadata service answer inside the VM.

`firemage-only` is the mode the rest of the stack is built around: every allowed destination is a rule in an egress policy, HTTPS is inspected through the Firemage CA, private services are reached through TCP tunnels, and [monitoring](MONITORING.md) records each request with its verdict. A `firemage-only` VM without a policy can reach nothing.

## CLI

```sh
firemage network create --name build --subnet 10.77.2.0/29 --gateway 10.77.2.1 --policy firemage-only
firemage network create --name cache --subnet 10.77.3.0/29 --gateway 10.77.3.1 --policy host-only --host-address 10.77.3.1
firemage network suggest build            # a free address and MAC for the next VM
firemage network list
firemage network traffic build --since 0  # monitored bytes and denied packets per VM
```

`--file NETWORK.toml` takes the same fields as a document, and `--replace` updates an existing network of that name instead of failing, so a workflow can rerun its setup. Renaming keeps VM references and live connections. Changing the subnet, gateway or policy, or deleting the network, requires detaching every VM first; in [direct mode](DIRECT.md) the same rules apply.

## Related

[Egress](EGRESS.md) for rules and tunnels, [Monitoring](MONITORING.md) for what each policy records, [Jobs](JOBS.md) and [Persistent VMs](VMS.md) for attaching a VM.
