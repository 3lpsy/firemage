//! Host isolation and process limits in the VM inspector.
mod editor;
pub use editor::LimitsEditor;
mod mode;
mod model;
pub use mode::IsolationMode;

mod view;
pub use view::*;
