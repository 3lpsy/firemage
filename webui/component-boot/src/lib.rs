//! Copied boot files and post-setup userdata for a selected VM.
mod editor;
pub use editor::BootEditor;
mod files;
mod guest_agent;
pub use guest_agent::use_raw_usb_requirement;
mod launch_plan;
mod preview;
mod userdata;
pub use preview::AssetPreview;
pub use userdata::{UserdataSource, apply_userdata, candidates};
mod inventory;
#[cfg(test)]
mod tests;
mod view;
pub use view::Boot;

mod memory;
pub use memory::MemoryManagementFields;
