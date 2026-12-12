# bench

`firemage-bench`, the dispatch-only benchmark of the mount sync engine. It pairs the candidate engine against a fixed baseline in one VM, checks every sync with its own oracle and writes reports that aggregate across shards ([docs/internal/CI.md](../docs/internal/CI.md), Sync benchmark).

The crate sits outside `crates/` and is not a default member, so a plain `cargo build` or `cargo test` skips it and no shipped crate depends on it. Its manifest names every target path and uses only dependencies the shipped crates already lock. Unit tests run with `just cargo-test-bench`.

## Commands

- `baseline --source --baseline` copies the candidate's `crates/mount-bench` onto a pristine worktree of the `BASELINE` commit. It drops only the approved `benchmark-faults` feature, swaps only the driver's lock package and refuses any other difference.
- `manifest` writes `benchmark.json` for a built bundle: the harness, the three probes (`firemage-mount-bench`, `-baseline`, `-faults`), and for the guests shard `firemage` and `firemage-guest`. It records every file's size and SHA-256, the candidate commit, `rustc` and the build image.
- `run --bundle --results --shard [--case] [--mode] [--revision] --confirm` measures one shard. Without `--confirm` it exits with status 2 and changes nothing.
- `aggregate --manifest --output REPORTS...` verifies shard reports against the manifest and the exact expected rows and writes `performance.json` under the output directory. It exits 1 unless the selected scope is complete.
- `guests` is hidden. `run --shard guests` starts it inside the namespace.

## How a run works

- The outer controller verifies the bundle against its manifest and stages a private copy under `/var/tmp`. It then re-executes the staged harness as root, through `sudo -n` when needed, in new network, mount and PID namespaces, and gives it 100 minutes.
- Inside, the harness refuses a VM without exactly four CPUs and 7 to 8 GiB of memory, any interface but loopback, or a missing pre-staged tool. It needs 16 GiB of free scratch and never shrinks the corpus to fit. The `objects` shard also needs the Garage binary in `--fixtures` (default `/opt/firemage/fixtures`) at its pinned SHA-256.
- Probes run as the session identity, UID 1900000000, which no account, group or subordinate range may hold. Every child is stopped as a process group, owned scratch carries a `.firemage-benchmark` marker and is removed only by it, and the run fails if a mount, scratch directory or process survives.
- Paired cases alternate whether baseline or candidate runs first. Recovery fault cases run only the instrumented candidate and never compare speed.
- Twelve engine shards of the `full-v1-shards-v2` layout partition the versioned matrix exactly: `bulk-{local,protocol}-{large,medium,tiny}`, `idle-a`, `idle-b`, `interactive`, `special`, `recovery` and `objects`. The thirteenth, `guests`, is the real-guest suite.
- `objects` runs against the harness's own loopback SigV4 S3 fixture, or the pinned pre-staged Garage behind a counting proxy. `guests` first prepares a `firemage-test-host` host outside the namespace while the network still works, then runs six real-guest cases.
- `--mode first-sync` and `--mode worker-memory` are single-case diagnostics and never enter paired summaries. `--revision` picks `candidate`, `baseline` or `instrumented-candidate`.
- The corpus is deterministic: SHAKE256 blocks per file with fixed timestamps. The oracle walks both trees on its own and compares kind, mode, content hash, link target, xattrs and hardlink groups.
- Results go to `performance.json` (plus `guest-performance.json` for the guests shard), with a heartbeat in `benchmark-live.json` every five seconds.
