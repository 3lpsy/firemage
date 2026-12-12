# firemage-netmon

Kernel-facing half of per-VM network monitoring. It turns what crosses a VM's TAP into
`firemage_wire_network::NetworkEvent` rows and hands them to a `Sink`; it has no database or
runtime types.

## Capture points

- **AF_PACKET** on the host side of the TAP (`ETH_P_ALL`, bound before any traffic).
  Frames are read with `MSG_TRUNC` into a 2 KiB buffer, so byte counts use the wire
  length. `PACKET_OUTGOING` means host -> guest.
- **nflog** for the VM's `table netdev` drop rules (`log group N`, 128-byte copies).
  Ingress logs (hook 0, from the guest) start at the L3 header; egress logs (hook 1)
  start at the Ethernet header. `parse_message` branches on the hook.

## Rows

Flows are keyed by (proto, guest, guest port, remote, remote port) with the guest side
first, and coalesced per minute: one row per key per bucket, closed at the minute
boundary plus 5 s grace, on eviction (4096 live keys, oldest first) and at stop.

Verdict rule: a key nflog reported and AF_PACKET never saw as allowed is a `Drop` row
with `Denied`; a key with both is a `Flow` row with `Allowed` and `detail.denied_packets`;
without an nflog group every flow is `Unknown`.

Decoders run on the first payload-bearing packets of a flow only:

- TLS ClientHello on any TCP port: SNI -> `host`, ALPN -> `detail.alpn`. A hello that
  does not fit in the read is ignored.
- DNS on port 53 (UDP or TCP): one `Dns` row per query, emitted when the response
  arrives (`detail.rcode`, `detail.answers`) or after 5 s.
- HTTP/1.x request line on any TCP port: `method`, `path`, `host`.
- UDP 443 is tagged `detail.proto_guess = "quic"`.

Not decoded: TLS beyond the ClientHello, HTTP responses, QUIC, anything encrypted.

Above 20k packets/s flow accounting samples 1 of N (doubling per second, halving back)
with counts scaled and `detail.sampled = N`; markers record entering and leaving.
The pcap ring and nflog are never sampled.

## pcap

Optional classic pcap (Ethernet, snaplen 128 or 65535) in two halves: the active file
rotates over `<path>.1` at half the cap, so disk use never exceeds the cap.
`MergedPcap` streams both halves as one file. Reopening resumes a compatible, complete
active file. Invalid or truncated history returns an error without replacing either half.

## Capabilities

`CAP_NET_RAW` for AF_PACKET, `CAP_NET_ADMIN` for nflog. `nflog::probe()` is the preflight;
`OpenError::GroupBusy` means try the next group. `Session::start_reserved` takes a bound
nflog socket so rule installation cannot lose the selected group to another capture.

## Tests

Parsers, decoders, flow table, pcap ring, sampling and nflog message parsing run against
crafted bytes without privileges. Socket tests probe first and print `skipped: requires
CAP_NET_RAW` when they cannot open one. `tests/live.rs` is the ignored veth proof.

- Captures track both guest families and actual proxy peers. Owned inet NFLOG prefixes preserve capture direction; partial TCP/UDP frames retain counts without inventing transport ports or an allowed verdict.
