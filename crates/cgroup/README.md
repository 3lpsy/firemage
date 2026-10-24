Trusted cgroup v2 access and setup of the delegated parents Firemage's workers live in.

- Every walk starts at `/sys/fs/cgroup` and opens components with `O_NOFOLLOW`; each entry must be cgroup v2, root-owned and not group/other writable (`ensure_trusted`).
- `open_path` serves the raw USB worker groups; relative paths have 1-8 plain components (`ensure_relative`).
- `ensure_parent` creates a missing parent and enables controllers from the root down, under a process-wide lock. It writes only at the root, on cgroups it creates, or on an empty configured parent, and never removes anything.
- `plan_parent` is the read-only twin for diagnostics: the planned steps or the exact refusal. Both refuse existing systemd units, cgroups with processes and the daemon's own cgroup or its relatives.
- `decide` and `ensure_unrelated` are the pure rules, unit-tested without a cgroup hierarchy.
