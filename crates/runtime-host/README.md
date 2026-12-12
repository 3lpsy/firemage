# firemage-runtime-host

What a carved `firemage-runtime-*` subsystem crate needs from the runtime, with no runtime types,
so a subsystem builds and tests without `firemage-runtime`.

- `Core`: the database handle, server config, the shared `Locks` table, operation admission and
  the VM and run directory layout. `Vms`, `Networks`, `Egress`, `Guests` and `Resources` add
  what only the runtime can answer: VM process and live-update state, network fencing and
  monitoring, the egress manager, guest connections and owner-scoped resource clients.
- Each trait is `Send + Sync` and `#[async_trait]`, used as `&dyn`, so a subsystem's code is
  compiled once in its own crate rather than monomorphized into the runtime. `Runtime`
  implements every trait by delegating to its inherent methods.
- `Locks` is the runtime's per-VM and named lock table. Subsystems and the runtime take the same
  locks through it, in the same order as before the split.
- `OperationGate` freezes new operations for a server update. `spawn_operation` and
  `spawn_blocking_operation` keep the caller's admission until detached work finishes. The
  admission lives in one task-local here, so carved crates and the runtime share it.
  `spawn_admitted` takes a fresh admission for work a request starts and does not wait for.
- `DataDirectoryLock` is the engine's locked `server.lock`, shared by every local authority
  derived from it.

A method joins a trait only when a carved crate calls it.
