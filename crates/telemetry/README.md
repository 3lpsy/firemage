# firemage-telemetry

Optional export of the server's traces to an OTLP/HTTP collector, in the shape the sibling
projects use. With `telemetry.tracing.enabled = false` (the default) nothing here runs: no
provider, no thread, no client, and the header file is never opened.

- `TracingRuntime::new(settings, version, revision)`: validates the settings, reads the private
  header file, starts the exporter thread and installs the global provider. `shutdown()` flushes
  within five seconds; dropping it does the same.
- `trace_request`: the axum middleware. One `http.request.handle` server span per request,
  continued from a valid `traceparent`, answered with the span's own `traceparent` header.
  `/health` is not traced.
- `processor`: a queue of 256 spans sent in batches of 32. A full queue drops spans and counts
  them (`TracingRuntime::statistics`); it never blocks a request.
- `transport`: HTTPS only, protobuf, no redirects, no proxy, two-second timeouts.
- `outage`: a collector that stops taking batches is one `Telemetry export failed` warning at
  the 1st, 2nd, 4th... failed batch, with the collector's host and the reason, and one
  `Telemetry export recovered` line when it takes one again.
- `policy`: the allow-list. A span leaves only if its scope is `firemage.explicit`, its name is
  `http.request.handle`, `database.query` or an `Operation`'s, and every attribute is one of:
  method, route template, status, `error.type`, `db.system.name`, the actor id, the VM id, the
  worker job, the kind of destination of an outbound call, its resend count, its item count and
  the statement count. Events and links are dropped. A token, a body, a VM name, a guest path or
  a command argument has no attribute to travel in.

Settings are `[server.telemetry.tracing]`; `docs/TRACING.md` says what a deployment sets.
