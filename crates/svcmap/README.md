Portable service map definitions and host grants.

- Listener, route, secret-reference and backend TLS types compile for native and WASM callers.
- Publishing and monitoring default off; grants separately authorize public binds, privileged ports, UDP and unverified TLS.
- Exact hostname validation, bind overlap checks and bounded limits are shared across all entrypoints.
