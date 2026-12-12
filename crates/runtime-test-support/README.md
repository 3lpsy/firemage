# firemage-runtime-test-support

`TestHost`, the runtime stand-in that carved `firemage-runtime-*` crates test against, so their
tests never compile `firemage-runtime` and with it a second copy of the subsystem.

- It holds a real database (usually in-memory SQLite), a server config, the shared `Locks` table
  and an `OperationGate`, and implements the `firemage-runtime-host` traits. Paths come from
  the traits' own provided methods, so the layout matches the runtime's.
- `define(owner, spec)` inserts a VM row with the spec as given. `Runtime::define` normalizes
  and validates first, so a test that needs that belongs in the runtime.
- A callback only the runtime can answer (process liveness, routing, egress composition) panics
  with "not provided by the test host". A test never passes on a stubbed guess.

Credential tests record the guest PID and process start at boot. A test can start an egress manager in its data directory. Restarting the fixture recreates its in-memory services and retains the recorded boot identities.
