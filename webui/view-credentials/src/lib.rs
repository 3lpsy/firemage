//! Credential catalogs and VM access use the same owner-scoped resources.
mod activity;
mod bindings;
mod common;
mod keys;
mod picker;
mod trust;
mod upload;
pub use bindings::VmCredentials;
pub use picker::CredentialPicker;
mod validity;

mod page;
pub use page::*;
