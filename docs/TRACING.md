# Server tracing

Firemage's server can export its traces over verified HTTPS OTLP/HTTP. It is off by default and
only runtime configuration turns it on. The CLI, direct mode and sandboxed workers start no
exporter. Local logs, their filters, redaction and rotation are unchanged.

## Settings

The host-owned `[server.telemetry.tracing]` table, or one `FIREMAGE_TRACING_*` variable (or
`--tracing-*` flag) per key. A single key overrides the same key of the table; the table may
also come whole from `FIREMAGE_TELEMETRY` or `--telemetry` as TOML.

| Key | Variable | Default | Meaning |
|---|---|---|---|
| `enabled` | `FIREMAGE_TRACING_ENABLED` | `false` | Disabled opens no credential file and creates no exporter |
| `endpoint` | `FIREMAGE_TRACING_ENDPOINT` | empty | Complete HTTPS traces URL, no credentials, query or fragment |
| `headers_file` | `FIREMAGE_TRACING_HEADERS_FILE` | none | Private JSON object of export headers, such as Authorization |
| `sample_rate` | `FIREMAGE_TRACING_SAMPLE_RATE` | `0.1` | 0 through 1; a caller's sampled flag cannot raise it |
| `service_name` | `FIREMAGE_TRACING_SERVICE_NAME` | `firemage` | Bounded identifier |
| `environment` | `FIREMAGE_TRACING_ENVIRONMENT` | `production` | Bounded identifier |

A deployment that turns tracing on sets:

```toml
[server.telemetry.tracing]
enabled = true
endpoint = "https://collector.example.com/v1/traces"
headers_file = "/etc/firemage/tracing-headers.json"
```

The management API cannot edit this table. Header values live only in the private file: a
bounded regular file without access for other users (service-group read is allowed). A bad
setting stops the start. A collector that is down does not: spans queue (256), leave in batches
of 32 with a two-second deadline, and are dropped and counted beyond that. An outage is one
`Telemetry export failed` warning at the 1st, 2nd, 4th... lost batch with the collector's host
and the reason, and one `Telemetry export recovered` line when a batch goes through again.
Redirects, ambient proxies and unverified certificates are refused; the endpoint is used as is.

## What a trace holds

- `http.request.handle`: one server span per request except `/health`, WebSocket upgrades and
  streamed bodies included (the span ends with the body; an event stream's ends with its
  head, so a VM's log follow is no hours-long span). It continues a valid W3C `traceparent`
  (no baggage or tracestate) only from a local peer: a client of the Unix socket, which its
  `unix_socket_mode` limits to the service user or `unix_socket_gid`, or a front on loopback.
  Any other peer starts a new trace. The response carries the span's own.
- `database.query`: one client span per SQLite statement under the current span, timing only.
  A statement at least `log_slow_query_ms` (200 ms) long logs a `slow query` warning without the
  statement.
- Units of work, each one span with a fixed name: `startup.recovery`, `startup.migrations`,
  `vm.create`, `vm.edit`, `vm.duplicate`, `vm.delete`, `vm.prepare`, `vm.configure`,
  `vm.start`, `vm.pause`, `vm.resume`, `vm.shutdown`, `vm.stop`, `vm.restart`, `vm.refresh`,
  `vm.snapshot`, `vm.restore`, `vm.metadata`, `vm.rebuild`, `manifest.apply`, `image.fetch`,
  `asset.import`, `asset.refresh`, `mount.sync`, `mount.detach`, `svcmap.start`,
  `hardware.attach`, `hardware.reconnect`, `hardware.detach`, `shell.session`, `update.install`
  and the background passes `worker.log_prune`, `worker.run_retention`,
  `worker.network_recovery`, `worker.credential_refresh`.
- `vm.reconcile`: a refresh-loop pass that changed a VM's state or error, or newly failed,
  with the VM's id. It is recorded when the pass ends and has no children.
- `mount.transfer`: one request of a mount's sync worker (scan, read, write or remove) that its
  object-store broker served, with the mount's id; its `s3.*` calls are its children.
- Calls that leave the process are client spans naming the kind of destination, never its
  host: `oidc.*` (`openid`), `registry.*` (`registry`), `http.download` (`http`), `git.fetch`
  (`git`), `s3.*` (`s3`), `vault.read` (`vault`), `imds.credentials` (`imds`), `update.check`
  and `update.download` (`release`), `egress.request` (`upstream`, one per guest request or
  tunnel the gateway relays), `firecracker.request` and `firecracker.spawn` (`firecracker`) and
  `guest.call` (`guest`). Each logs one closing line: `outbound call finished` at debug, or a
  warning when it failed, was answered outside 2xx, was dropped or took at least
  `log_slow_outbound_ms` (30 seconds). The line names the host and, where it holds no secret, the
  path; the span does not. A failed call's line carries its error text, except where that
  text can hold a URL, a path, an object key, a token or a guest's output (registries,
  downloads, Git, object storage, Vault, instance metadata, OpenID, the release server, egress
  upstreams, Firecracker and the guest): those say a fixed reason and the caller logs the error.
  A `firecracker.spawn` whose VMM died before its API answered carries `process.exit.code`. No
  `traceparent` is sent to a third party, and a guest's own is never read.
- Work handed to another task or thread continues its caller's trace.

Attributes come from a fixed list: method, route template, status, error category,
`db.system.name`, the actor's id, the VM's id, the mount's id, the job, the destination kind,
resend, item and statement counts, and a subprocess exit code. Bodies, queries, headers, raw
URLs, VM names, guest paths, users' names and command arguments never leave the process.

Polls are not traced: idle 5 s refresh ticks, Firecracker and guest status probes, a mount
worker's cached-scan polls, raw USB transfer counter samples and the service map and hardware
reconcile ticks. Their failures still log.

## Logs

The server logs `server tracing configured` at start, with `on` and the service, environment
and sample rate, or `off`; it never names the endpoint or a header. `log_slow_query_ms` and
`log_slow_outbound_ms` are server keys (see CONFIG.md), also `FIREMAGE_LOG_SLOW_QUERY_MS` and
`FIREMAGE_LOG_SLOW_OUTBOUND_MS`.

Every line logged inside a request or a unit carries `trace_id` in its span fields, in text and
JSON alike; JSON log files also carry top-level `trace_id`, `span_id` and `trace_flags` from
the active context, which event fields cannot spoof. Request lines add `db_statements` and
`db_ms`.

Resources identify service, environment, release and, when the builder sets
`FIREMAGE_SOURCE_REVISION`, the source revision. Browser RUM settings advertise tracing only
after the server runtime started; browser telemetry is separately opt-in (see RUM.md).
