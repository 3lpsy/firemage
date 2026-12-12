//! Validated TOML editing with optimistic revisions and restart information.
mod draft;
mod editor;
mod effective;
mod outbound;
mod secret;
mod updater;
mod value;

mod page;
pub use page::*;
