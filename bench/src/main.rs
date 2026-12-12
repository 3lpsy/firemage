//! The dispatch-only sync-engine benchmark: generated workloads, paired baseline and candidate
//! probes in one VM, an independent oracle, and reports that aggregate across shards. Dispatched
//! by `ci-bench.yml`; `docs/internal/CI.md` (Sync benchmark) describes the lane.
mod aggregate;
mod baseline;
mod bundle;
mod cli;
mod control;
mod corpus;
mod error;
mod guests;
mod jsonio;
mod matrix;
mod metrics;
mod objects;
mod oracle;
mod recovery;
mod report;
mod runner;
mod scenarios;
mod session;
mod worker;

fn main() {
    std::process::exit(cli::main());
}
