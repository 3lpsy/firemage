# firemage-trace-context

Names the units of work worth a span and carries their trace context across asynchronous work.
It installs no provider, exporter, worker or network client: until `firemage-telemetry` does,
every span here is a no-op and only the `tracing` side remains.

- `Operation`: the fixed vocabulary (`vm.start`, `image.fetch`, `registry.blob`, ...). A span's
  name is always one of these, never text from a request, a VM or a guest.
- `operation(name, future)` and `operation_result(name, future)`: one span around a unit. The
  second marks the span failed when the unit returns `Err`. A unit that is dropped before it
  ends is marked cancelled.
- `Unit::new(name).with_vm(..).with_mount(..).with_job(..).with_run(..).with_items(..)`: the
  same with the attributes a span may carry. Values are checked: an id or a count, never free
  text. `run_blocking(work)` runs blocking work as a unit; `record(started, is_failed)` records
  one after the fact, for a poll that learns only at its end whether it changed anything.
- An outbound unit (`Operation::destination`: `openid`, `registry`, `http`, `git`, `s3`,
  `vault`, `imds`, `release`, `upstream`, `firecracker`, `guest`) is a client span that
  names its destination's kind, never its host. Inside it `note_status(code)`,
  `note_resends(count)`, `note_peer(host, path)` and `note_upstream_code(code)` record what its
  one closing line says: `outbound call finished` at debug, or a warning when it failed, was
  answered outside 2xx, was dropped or took longer than `set_slow_outbound_threshold`. A failed
  call's line carries its error text; `run_reported(future, reason)` says a fixed reason instead
  where that text can hold a URL, a path, an object key, a token or a guest's output.
  `traceparent()` is the header that continues the trace at a service that reads it.
- Each unit also opens a `tracing` span with `op` and, when known, `trace_id` and the `run_id`
  of `with_run`, so every line logged inside carries them. Work inside the process logs one
  `debug` line with its `elapsed_ms` when it ends.
- `in_current_context(future)` and `in_current_context_blocking(work)`: keep the trace across
  `tokio::spawn` and `spawn_blocking`.
- `parent(headers)`: the validated W3C `traceparent` of a request, without baggage.
- `current_identity()`: the trace and span ids of the current context, for log lines.
- `database_query(elapsed)`: a `database.query` span under the current one, and a warning with
  no statement in it when the query took longer than `set_slow_query_threshold`.
- `count_statements(future)`: how many statements the unit ran and how long they took, carried
  in the trace context; a scope adds its totals to the one around it.
- `note_actor(id)`, `note_vm(id)`: who asks and for which VM, on the request's span.

The `capture` feature adds `captured_spans()`, an in-memory provider for tests that assert what
a unit exports.

Never pass a token, a body, a VM name, a guest path or a command argument to anything here.
