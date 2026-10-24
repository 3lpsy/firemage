//! Service map editing, VM attachments and inbound connection history.
mod attachments;
mod controls;
mod editor;
mod fields;
mod form;
mod form_types;
mod identity;
mod names;
mod routes;
mod sections;
mod summary;
#[cfg(test)]
mod tests;
mod traffic;
mod vm;
mod vm_editor;
pub use attachments::{ServiceFields, apply, from_spec};
pub use editor::ServiceEditor;
pub use form::ServiceForm;
pub use summary::{ServiceSummary, listener_label, state_label};
pub use traffic::ServiceTraffic;
pub use vm::VmServices;
pub const STYLE: &str = include_str!("style.css");
