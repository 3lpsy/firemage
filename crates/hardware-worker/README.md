Confined usbmuxd, Bluetooth and raw USB workers with host-owned authorization.

- Capped at 64 guest connections per VM and 256 host-wide; TCP/Unix inherited transports have explicit domain checks.
- Shared bubblewrap/seccomp launcher exposes no host service paths or network namespace.
- usbmuxd pairing replies and Bluetooth typed messages use bounded sealed memory files over private IPC.
- Bluetooth runs a private daemon and filtered frontend; the guest edge authenticates anonymously.
- Host authority validates broker requests; raw device workers wait for fresh host endpoint confirmation after layout changes.
- Raw transfer counters use fixed, size-sealed atomic memory read-only in the host. Short jobs and immediate revocation retain accepted/completed counts without waiting for worker IPC; an abrupt kill may interrupt final byte accounting.
- The USBFS adapter receives an exact device FD and fixed layout callback. Revoke and Drop signal its pidfd; a dedicated reaper owns waiting. Bounded shutdown never substitutes for the host's empty-cgroup restoration check.
