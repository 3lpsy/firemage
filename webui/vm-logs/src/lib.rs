//! VM Logs sub tab: the per-VM event log with server-side filters and a live tail.
mod api;
mod filter_row;
mod filters;
mod format;
mod line;
mod lines;
mod sources;
mod summary;
mod tail;
mod view;

pub use view::VmLogs;

#[cfg(test)]
mod tests;
