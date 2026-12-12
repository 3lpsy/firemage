# test-host

Drives a real Firemage host on a disposable Linux machine. `acceptance` and the `firemage-bench` guests shard both build on it ([docs/internal/CI.md](../../docs/internal/CI.md)).

- `lane`: the forge-ci bundle-harness request (schema 1, 64 KiB at most, plain absolute paths, a results file directly in the work root, distinct known cases) and its `Results`. A case passes only when its work and its cleanup both succeed, and the results file is created once, never replaced.
- `lane::run_privileged` re-runs a program as root through `sudo -n`. Past its patience the session gets SIGTERM, and five minutes later its process group gets SIGKILL. A killed session reports nothing and counts as unclean.
- The root side calls `begin_root_session` first. It leads its own process group, and SIGTERM, SIGINT, SIGHUP, its budget, EOF on the stdin lifeline or the loss of `sudo` all set the stop flag that `wait` and `process` check.
- `host::Host::prepare` needs root and changes the machine. It installs missing tools with dnf, requires read-write `/dev/kvm`, installs the candidate binaries and the pinned Firecracker release in `/var/lib/firemage-<tag>-<pid>`, and picks 1024 UIDs and GIDs no account, group or subordinate range uses. It fetches the pinned guest kernel and packs the Alpine root filesystem as ext4 without mounting it.
- `fetch_pinned` downloads through curl over HTTPS only and deletes the file unless its SHA-256 matches the pin.
- `session::Session` runs one `firemage serve` over HTTPS with a self-signed certificate on a private data directory. It bootstraps the `operator` account, logs in, and offers an API client that trusts only that certificate, the CLI, and guest helpers. Sessions run one at a time because they share a route table and rule priority.
- `guest::definition` builds a VM that runs a script from its seed disk and writes `/firemage/output/exit-code`, on the image's own `/init` (`managed-v1` contract).
- `cleanup::dispose` runs `firemage direct dispose --yes --force` with the session's runtime flags. `leftovers` lists surviving processes, mounts and dummy links, and a scan that cannot read `/proc` reports that instead of passing.
- `process` bounds every command by a deadline and an 8 MiB capture. The `*_through_stop` variants ignore stop requests so disposal can finish.
