Explicit outbound routes and destination DNS choices for native and WASM callers.

`OutboundConnection` stores a required Direct or owner-scoped proxy reference and
an optional DNS override. `validate` checks structure; the caller must resolve
aliases to IDs and enforce ownership before connecting. Inline credentials and
legacy default routes are deliberately outside this persisted type.

`effective_dns` applies a resource override before the selected proxy's DNS
setting. Direct always resolves on the server. A proxy without either setting
fails, so legacy proxy DNS cannot silently become server DNS during migration.

This crate performs no I/O and holds no resolved credentials or sockets.
