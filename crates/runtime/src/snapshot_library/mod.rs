mod capture;
mod catalog;
mod compatibility;
mod import_file;
mod publication;
mod recovery;
mod restore;

mod restore_files;
pub(crate) use restore_files::preserve_diagnostics;
#[cfg(test)]
#[path = "tests/commit_recovery_tests.rs"]
mod commit_recovery_tests;
#[cfg(test)]
#[path = "tests/resource_restore_tests.rs"]
mod resource_restore_tests;
#[cfg(test)]
#[path = "tests/restore_tests.rs"]
mod restore_tests;
#[cfg(test)]
mod tests;
