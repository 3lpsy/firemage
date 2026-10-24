Shared Linux confinement for service-map and hardware protocol workers.

- Bubblewrap removes host networking, filesystems, capabilities and ambient descriptors.
- Pinned executable and system libraries; fixed internal worker entry points.
- Non-root credentials, parent-death handling, resource limits and seccomp.
- `spawn_die_with_parent` forks each worker, mount workers included, from one process-lifetime thread. `PR_SET_PDEATHSIG` fires when the forking thread exits, so pooled threads must not fork workers.
- Workers inherit the parent's log level through `FIREMAGE_WORKER_LOG`. Their stderr is a pipe the parent relays into its log under `LaunchConfig::label`, and `WorkerProcess::report_exit` logs an exit the parent did not ask for with the last lines.
- Optional private D-Bus resources contain the fixed daemon, generated config, synthetic account files, `/dev/null` and a private socket directory.
- The private-bus profile permits Unix connections inside that namespace; ordinary workers cannot create sockets.

- The USBFS profile allows transfer/control ioctls only on its inherited device FD; hub and generic driver ioctls remain denied. Process ownership can transfer to a dedicated reaper for USB ioctls that outlive revocation.
