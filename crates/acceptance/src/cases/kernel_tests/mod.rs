//! Case `kernel-tests`: runs the 20 privileged, kernel-namespace, protected-directory, and
//! passwd-user Rust tests compiled by `[targets.kernel-tests]` and staged under `bundle_root/tests/`.

mod parse;
mod runner;

#[cfg(test)]
pub(crate) use parse::{PasswdUser, TestSummary, parse_libtest_summary, select_non_root_user};
pub use runner::{KERNEL_TEST_BINS, run};
