//! Subscriber setup for every process the `firemage` binary becomes: the server, CLI verbs and
//! sandboxed workers. Stderr always; a log file once configuration names one; worker stderr
//! relayed through the parent. Every sink scrubs credentials before writing.
mod dedup;
mod exit;
mod file;
mod filter;
mod init;
mod json;
mod profile;
mod relay;
mod render;
mod stderr;
mod tail;
mod worker;

#[cfg(any(test, feature = "capture"))]
mod capture;

pub use dedup::Dedup;
pub use exit::describe_exit;
pub use file::attach_file;
pub use init::{init, report_fatal};
pub use profile::{Format, Profile};
pub use relay::{StderrRelay, WorkerLabel, WorkerVms, spawn_relayed};
pub use tail::{file_tail, last_lines};
pub use worker::{WORKER_ENV, run_worker, worker_env};

#[cfg(feature = "capture")]
pub use capture::{Captured, capture};
