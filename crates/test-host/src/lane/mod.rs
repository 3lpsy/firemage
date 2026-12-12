//! The forge-ci guest lane: the bundle-harness request and results, and the root session that
//! runs a harness's cases under `sudo` with its own deadline and cleanup.

mod escalate;
mod request;
mod signals;

pub use escalate::{OUTCOME_PREFIX, report, run_privileged};
pub use request::{Outcome, Request, Results, is_plain_absolute};
pub use signals::{begin_root_session, is_stop_requested};
