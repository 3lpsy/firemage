mod history;
mod presentation;
pub(crate) use presentation::clear_resolution_metadata;
mod store;
mod view;
mod watch;

mod cleanup;
mod failure;
#[cfg(test)]
#[path = "tests/resolution_tests.rs"]
mod resolution_tests;
#[cfg(test)]
mod tests;
