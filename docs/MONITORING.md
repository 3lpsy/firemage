# Network monitoring

Monitoring records what a VM's network does, per run for Jobs and as one history for Persistent VMs, without storing request bodies.

## Levels

Set `monitoring = { network = true, level = "metadata" }` on the VM, or `--monitor metadata|pcap` on `vm create` and per run on `vm start`. `metadata` records rows only; `pcap` also keeps a packet capture. Off is the default.

## What is recorded

| Kind | One row per | Contents |
| --- | --- | --- |
| `flow` | 5-tuple per minute | Protocol, addresses, ports, bytes each way, a host guess from SNI, DNS or a plaintext HTTP Host line |
| `http` | Proxy request | Method, host, path with query names only, status, matched rule, verdict, reason, bytes, duration, request headers with credentials redacted |
| `tunnel` | Tunnel session | Tunnel name, target, bytes each way |
| `dns` | Query | Name and answers, when the policy lets DNS through |
| `drop` | Denied 5-tuple per minute | Packets nftables dropped, reported through nflog |
| `marker` | Event | `boot` and `stop` for Persistent VMs, `row-cap`, `sampling`, `dropped`, `nflog-unavailable` |

Verdicts: `allowed`, `denied`, `failed` (a proxy could not reach the upstream, or it did not answer within the rule's timeout), `proxied` (a flow into the gateway's proxy or tunnel port; the request's own verdict is its `http` or `tunnel` row) and `unknown` (nflog unavailable, so denials could not be observed). What each [network](NETWORKS.md) mode can show follows from what it lets through: an isolated VM produces only drops and counters, a firemage-only VM produces proxy and tunnel rows plus drops for everything else.

## Limits

| Limit | Default | Behaviour past it |
| --- | --- | --- |
| Rows per run or VM | 256,000 | A `row-cap` marker; totals continue |
| Pcap size | 256 MiB | Two-file ring, `network.pcap` and `network.pcap.1` |
| Frame bytes in pcap | 128 | Full frames only with the host setting `network_pcap_full = true` |
| Live flows | 4,096 | Oldest buckets are flushed |
| Packet rate | 20,000 per second | Sampling, recorded as a `sampling` marker with the ratio |

Rows live in the database; pcaps live under the VM's directory, `runs/<run>/network.pcap` for a Job run and `network.pcap` beside a Persistent VM's disks. Run and VM deletion remove them; `vm network clear` removes rows and pcap of a finished run or stopped VM and is refused while capturing.

## Privacy

Bodies are never stored, and of the response only `content-type` and `content-length` are kept. Request headers are snapshotted before credential injection, so injected and signed values are never captured; `authorization`, `proxy-authorization`, `cookie` and any header a rule writes appear as `<redacted>`. Other request headers are stored as sent, up to 512 bytes each, HTTPS included since the proxy decrypts, so a workload that carries its own credential under another name (an `X-Api-Key`, for instance) should expect it in the rows. Query values are dropped, names kept. Inside the pcap, traffic to the proxy is TLS to the Firemage CA, so only CONNECT lines, DNS and plaintext HTTP are readable, and only their first 128 bytes unless full capture is enabled.

## CLI

```sh
firemage vm start builder --monitor pcap
firemage vm network summary builder --run latest
firemage vm network events builder --run latest --kind http,drop --verdict denied
firemage vm network export builder --run latest -o network.jsonl
firemage vm network pcap builder --run latest -o network.pcap
firemage network traffic build --since 0        # per-VM totals on a network
firemage vm network clear builder --run 3 --yes  # administrator
```

`--run` takes a run id, a run number, `latest` or `first`. `events` and `export` share the filters `--kind`, `--verdict`, `--q` (host, address, path or rule substring), `--port`, `--since` and `--until` in milliseconds; `events` pages with `--before` and `--limit` (1,000 at most). The CLI export writes up to 1,000 rows as JSON lines; the API export route serves up to 100,000. The web UI shows the same data as the VM's Network tab and the Networks page traffic view.

## Host prerequisites

Capture opens an AF_PACKET socket on the VM's TAP and binds an nflog group, so the server needs `CAP_NET_RAW` and the `nfnetlink_log`, `nft_log` and `nft_limit` kernel modules. Without nflog the VM still starts, marked `nflog-unavailable`, and flows are `unknown` instead of `denied`. `firemage direct check --strict` reports these findings before a run.

## Related

[Egress](EGRESS.md), [Networks](NETWORKS.md), [Config](CONFIG.md) for `network_max_rows`, `network_pcap_max_bytes` and `network_pcap_full`.
