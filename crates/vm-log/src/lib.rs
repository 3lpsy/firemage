//! Per-VM event log storage with rotation, filtered reads and live notices.
mod notice;
mod read;
mod segments;
mod store;

pub use notice::VmLogNotice;
pub use store::{DEFAULT_CAP, DEFAULT_SEGMENT, VmLogs};

#[cfg(test)]
mod tests;
