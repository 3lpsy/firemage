//! Hardware grant forms, VM access and bounded operation metadata.
pub mod api;
mod editor;
mod events;
mod grant_form;
pub mod labels;
mod prerequisites;
mod vm;
pub use editor::GrantEditor;
pub use events::Events;
pub use vm::VmHardwareView;
#[cfg(test)]
mod tests;

mod view;
pub use view::*;
