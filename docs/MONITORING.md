# Network monitoring

Monitoring keeps a separate history per Job run and one history for each
Persistent VM. Metadata excludes request bodies; optional pcap captures packet
bytes.

Inbound [Services](SERVICES.md#monitoring) have separate, opt-in connection
metadata on the service map and VM Services pages. It includes route and run
attribution, protocol and byte totals; enabling VM network monitoring does not
enable service-map monitoring.

## Levels

Set `monitoring = { network = true, level = "metadata" }` on the VM, or `--monitor
metadata|pcap` on `vm create` and per run on `vm start`. `metadata` records rows only;
`pcap` also keeps a packet capture. Off is the default.

## What is recorded

| Kind | One row per | Contents |
| --- | --- | --- |
| `flow` | 5-tuple per minute | Protocol, addresses, ports, bytes each way, a host guess from SNI, DNS or a plaintext HTTP Host line |
| `http` | Proxy request | Method, host, path with query names only, status, matched rule, verdict, reason, bytes, duration, request headers with credentials redacted |
| `tunnel` | TCP/Unix tunnel session or SOCKS event | Target, bytes each way; SOCKS details include transport, DNS mode and matched rule origin |
| `dns` | Query | Name and answers, when the policy lets DNS through |
| `drop` | Denied 5-tuple per minute | Packets nftables dropped, reported through nflog |
| `marker` | Event | `boot` and `stop` for Persistent VMs, `row-cap`, `sampling`, `dropped`, `nflog-unavailable` |

Verdicts distinguish policy decisions from connection failures:

| Verdict | Meaning |
| --- | --- |
| `allowed` | Traffic passed the applicable policy |
| `denied` | A policy blocked the traffic |
| `failed` | A proxy connection or upstream request failed, including timeouts |
| `proxied` | A flow reached a gateway listener; its `http` or `tunnel` row holds the request outcome |
| `unknown` | Nflog was unavailable, so denied traffic could not be identified |

Available rows depend on [network policy](NETWORKS.md). Firemage-only VMs
produce HTTP, SOCKS and tunnel events, plus drops for blocked traffic.

## WebSocket connections

WebSocket attempts and connections remain `http` rows. Use the HTTP view's protocol
selector to filter them. An accepted connection
has one row with cumulative directional bytes and an open, closed or interrupted
state. Its details include update time and a local termination reason. Metadata
does not contain messages, subprotocol values or remote close text. Existing rows
can receive final updates after the row cap; updates do not add rows or double-count
bytes. A process restart preserves the last measured totals and marks unfinished
connections interrupted.

The separate pcap setting still captures packet bytes: plaintext `ws` traffic can
appear in it, subject to the configured capture length. Metadata redaction does
not redact a pcap.

## SOCKS5 connections

SOCKS5 uses `kind = "tunnel"`, with `detail.protocol = "socks5"` and TCP or UDP
transport. There is no separate `socks` kind. UDP flows emit an admission event
and another event if they later fail. Failure events are capped at 16 per
association, plus its final control-session outcome. No SOCKS payloads or
upstream credentials are stored in metadata.

## Limits

| Limit | Default | Behaviour past it |
| --- | --- | --- |
| Rows per run or VM | 256,000 | A `row-cap` marker; totals continue |
| Pcap size | 256 MiB | Two-file ring, `network.pcap` and `network.pcap.1` |
| Frame bytes in pcap | 128 | Full frames, up to 65,535 bytes, only with the host setting `network_pcap_full = true` |
| Live flows | 4,096 | Oldest buckets are flushed |
| Packet rate | 20,000 per second | Sampling, recorded as a `sampling` marker with the ratio |

Rows live in the database; pcaps live under the VM's directory,
`runs/<run>/network.pcap` for a Job run and `network.pcap` beside a Persistent VM's
disks. Run deletion, including [`keep_latest`](JOBS.md#retention), and VM deletion
remove them; `vm network clear` removes rows and pcap of a finished run or stopped VM
and is refused while capturing.

DNS decoding continues across repeated requests on a reused socket. Each session
inspects at most 4,096 DNS payloads per second, counting queries, responses and
invalid packets. Excess inspections count toward dropped observations; traffic
byte and packet accounting continues.

## Privacy

Metadata never stores request bodies. Response metadata contains only
`content-type` and `content-length`. Request headers are captured before
credential injection; `authorization`, `proxy-authorization`, `cookie` and
headers written by a rule appear as `<redacted>`. Other headers retain up to
512 bytes, including in intercepted HTTPS. A workload's own token in another
header, such as `X-Api-Key`, can therefore appear in the log. Query names remain;
query values are removed.

Pcap contains packet bytes and does not apply metadata redaction. HTTPS payloads
on the guest-to-proxy leg are encrypted, but CONNECT lines, DNS and plaintext
HTTP can be visible. The default capture length is 128 bytes per frame.
[Service map](SERVICES.md) traffic also crosses the guest interface. When its
backend connection is plaintext, including after frontend TLS termination,
external clients' cookies and authorization headers can appear in the capture.

## CLI

```sh
firemage vm start builder --monitor pcap
firemage vm network summary builder --run latest
firemage vm network events builder --run latest --kind http,drop --verdict denied
firemage vm network events builder --run latest --kind tunnel
firemage vm network export builder --run latest -o network.jsonl
firemage vm network pcap builder --run latest -o network.pcap
firemage network traffic build --since 0        # per-VM totals on a network
firemage vm network clear builder --run 3 --yes  # administrator
```

`--run` accepts a run ID, number, `latest` or `first`. Events and export support
`--kind`, `--verdict`, `--q` for a host/address/path/rule substring, `--port`, and
`--since`/`--until` as epoch milliseconds. Events page newest first with
`--before` and `--limit`, at most 1,000 rows per page. Use the response's
`next_before` cursor for the next page.

Remote CLI and API exports contain up to 100,000 filtered rows as JSON lines.
The CLI accepts at most 256 MiB of downloaded export data. Direct-mode export
pages until it finishes or reaches that memory limit, checked between pages.
Use time filters to split larger exports.

The CLI accepts `--protocol http|websocket` in both direct and remote modes.
The VM Network tab and the Networks traffic view show the same stored events
and totals.

## Host prerequisites

Capture opens an AF_PACKET socket on the VM's TAP and binds an nflog group, so the
server needs `CAP_NET_RAW` and the `nfnetlink_log`, `nft_log` and `nft_limit` kernel
modules. Without nflog the VM still starts, marked `nflog-unavailable`, and flows are
`unknown` instead of `denied`. `firemage doctor` and `firemage direct -d DIR doctor`
report these findings before a run.

## Related

[Egress](EGRESS.md), [Networks](NETWORKS.md), [Config](CONFIG.md) for
`network_max_rows`, `network_pcap_max_bytes` and `network_pcap_full`.
