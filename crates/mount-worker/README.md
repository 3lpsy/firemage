# firemage-mount-worker

Supervised, confined process for each synchronized mount.

- Namespaces, a non-root host identity, syscall restrictions and descriptor cleanup precede guest parsing. Authorized roots stay identity-pinned and exclusively locked.
- The control thread inherits confinement; filtered thread-only clone flags permit it while process and namespace creation remain denied. Cancelled constructors keep their slot until the owned child is reaped.
- One data actor owns endpoints and the coordinator. A separate bounded control pump admits work and answers cached status, result polling and cancellation during long copies.
- Clone `WorkerClient` before waiting on admitted work; its mutex covers only short control exchanges. Consume results with `acknowledge_sync` so repeated recovery stays bounded.
- Queue contention returns typed Deferred results. Reserved revocations cancel retiring work and close queued descriptors while unrelated attachments keep their queue.
- Blocking work receives priority at the next durable mutation boundary. Background work can yield without losing accepted effects; retries share actual-work credit and caller deadlines.
- Cancellation admission does not prove writer completion. Independent stream shutdown and the sandboxed writer's pidfd fence remain the lifecycle backstop before ownership can be released.
- Private bind aliases preserve root-launch permissions. Initialization failures and unexpected exits retain their reason in host logs; `examples/confinement.rs` exercises source locking and streamed filesystem access.
