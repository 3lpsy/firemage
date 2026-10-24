//! VM mount attachment fields, live synchronization and compatibility hints.
mod editor;
mod fields;
mod form;
mod progress;
mod summary;
pub use editor::MountEditor;
pub use fields::MountFields;
pub use form::{MountForm, apply, attachments, from_spec};
pub use summary::Mounts;
#[cfg(test)]
mod tests;

pub use progress::{sync_label, sync_label_with_activity};

mod diagnostics;
mod retry;
pub use diagnostics::{Diagnostics, MountStatus, is_issue_active, is_issue_status, progress_label};
pub use retry::RetryMount;
pub const STYLE: &str = include_str!("style.css");

mod row;
pub use row::{direction, last_sync};
