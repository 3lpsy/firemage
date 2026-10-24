//! Highlighted code editing and display shared by every page that shows scripts or config.
mod changes;
mod chrome;
mod editor;
mod paint;
mod syntax;
mod view;
pub use editor::CodeEditor;
pub use syntax::{Class, Line, PAINT_MAX_BYTES, Syntax, is_likely_text};
pub use view::CodeView;
