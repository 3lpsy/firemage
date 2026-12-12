//! History tab of a Job VM: every run with state, exit code and disk usage, multi-select delete.
mod delete;
mod disk_usage;
mod overrides;
mod retention;
mod selection;
mod table;

#[cfg(test)]
mod tests;

mod view;
pub use view::*;
