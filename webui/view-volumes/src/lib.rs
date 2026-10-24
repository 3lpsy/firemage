//! VM-private volume rows for the VM form and the Storage tab's Volumes view.
mod fields;
mod form;
mod view;
pub use fields::VolumeFields;
pub use form::{VolumeForm, apply, from_spec, summary, volumes};
pub use view::Volumes;
#[cfg(test)]
mod tests;
