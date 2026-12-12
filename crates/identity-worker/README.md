# identity-worker

Parent side of the confined credential workers that `identity-ssh` and `identity-tls` launch.

- `Worker::launch` starts a `worker-sandbox` program under a non-root UID and GID. It sends `initialize-v1` with a stream descriptor, writes the length-prefixed initialization (3 MiB at most) and waits for `ready-v1`. Startup gets 15 seconds.
- At most 64 workers live per process. A launch past that fails at once with "capacity is busy" rather than waiting.
- `send` and `send_fds` hand a message and descriptors to a live worker within 2 seconds, and fail once the worker is stopped.
- `stop` cancels the worker and reaps it on a blocking thread, then releases its slot. Dropping the last handle does the same in the background.
- `events()` subscribes to the worker's `Event` reports. The reader checks each one (binding UUID shape, username and fingerprint characters and lengths) and stops for good at the first malformed or descriptor-carrying message.
- `Reason::description` gives every outcome a stable code and a user-facing message. The runtime stores both in credential activity.
- `Channel` is the async `UnixDatagram` wrapper both sides use, with descriptor passing and 4096-byte messages.
