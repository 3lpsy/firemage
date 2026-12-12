//! Reusable asset selection and per-VM destination fields.
mod form;
mod picker;
mod policy;
mod secret;
pub use form::{AttachmentForm, attachments, from_spec, secret_attachments};
pub use picker::AssetPicker;
#[cfg(test)]
mod tests;

mod view;
pub use view::*;
