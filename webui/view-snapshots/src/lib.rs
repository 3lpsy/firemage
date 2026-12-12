mod controls;
mod drawer;
mod inventory;
mod model;
mod requirements;
mod restore;
mod save;
mod upload;
mod vm_picker;
pub use controls::VmSnapshots;

#[cfg(test)]
mod tests;

mod page;
pub use page::*;
