#![cfg(target_os = "linux")]

mod directory;
mod group;
mod shutdown_admission;
pub mod signals;

pub use directory::{directory, directory_checked, ensure_root};
pub use group::{GROUP, STATE, session_group};
pub use shutdown_admission::Admission as ShutdownAdmission;
