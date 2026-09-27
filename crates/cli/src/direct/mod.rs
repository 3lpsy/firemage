mod apply;
mod check;
mod dispatch;
mod dispose;
mod init;
mod open;
mod run;

pub use check::ensure as ensure_preflight;
pub use dispatch::run;
pub use open::open_readonly;
pub use run::{RunOutcome, run_vm};
