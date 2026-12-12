# firemage-runtime-process

Identity checks for the Firecracker processes the runtime starts and stops.

- A process's identity is the boot id plus its start time from `/proc/<pid>/stat`, so a recycled
  PID never matches a recorded one. `is_alive` answers only for a running process with the
  recorded identity.
- `stop` opens a pidfd before signalling, so the kill reaches the process that was checked, and
  refuses the server's own PID.
- `from_socket` accepts a socket peer only when its command line names that socket as its
  `--api-sock`, compared by device and inode rather than by procfs path text.
