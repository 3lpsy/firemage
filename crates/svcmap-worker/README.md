Confined service-map workers and descriptor-based connection brokering.

- Each map runs unprivileged in private namespaces with a syscall allowlist and bounded resources.
- TCP workers receive only approved connected sockets; UDP workers receive opaque association data and never host-network datagram descriptors.
- Parent validates route generations and connection IDs before dispatching broker requests or monitoring observations.
- Early internal dispatch initializes only the worker, without opening application state or secrets.
- Launch, descriptor framing and seccomp are shared through `worker-sandbox`; this crate retains service-specific cgroup ownership, configuration and broker supervision.
- Every launch first runs `firemage-cgroup`'s `ensure_parent` on the delegated parent, then creates a per-worker child with the configured limits.
