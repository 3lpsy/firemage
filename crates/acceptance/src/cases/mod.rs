//! The scenarios, one per inventory case. Each starts from the prepared host and disposes what
//! it created, so a case's cleanup verdict is its own.

mod cli;
mod credentials;
mod egress;
mod firecracker;
mod hardware;
mod jail;
mod kernel_tests;
mod lifecycle;
mod mounts;
mod network;
mod oci;
mod run;
mod services;
mod shell;
mod snapshots;
mod ssh;
mod vault;

#[cfg(test)]
pub(crate) use hardware::{hardware_worker_uid, validate_balloon_config, validate_hw_report};
pub use kernel_tests::KERNEL_TEST_BINS;
#[cfg(test)]
pub(crate) use kernel_tests::{
    PasswdUser, TestSummary, parse_libtest_summary, select_non_root_user,
};
#[cfg(test)]
pub use oci::{manifest_toml, parse_boot_one, parse_boot_two};
pub use run::{CASES, LINK_PREFIX, PROBE, run};
#[cfg(test)]
pub use snapshots::highest_tick;
