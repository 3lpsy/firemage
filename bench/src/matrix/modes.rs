/// How a run measures: paired acceptance, or one first-sync or worker-memory diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    Acceptance,
    FirstSync,
    WorkerMemory,
}

/// Which probe a row measures: the candidate, the fixed baseline or the fault-enabled candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Revision {
    Candidate,
    Baseline,
    InstrumentedCandidate,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acceptance => "acceptance",
            Self::FirstSync => "first-sync",
            Self::WorkerMemory => "worker-memory",
        }
    }
}

impl Revision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Baseline => "baseline",
            Self::InstrumentedCandidate => "instrumented-candidate",
        }
    }
    /// The bundle binary that measures this revision.
    pub fn binary(self) -> &'static str {
        match self {
            Self::Candidate => "firemage-mount-bench",
            Self::Baseline => "firemage-mount-bench-baseline",
            Self::InstrumentedCandidate => "firemage-mount-bench-faults",
        }
    }
}
