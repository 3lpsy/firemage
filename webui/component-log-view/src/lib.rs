mod follow;
mod frame;
mod save;

pub use follow::{Edge, Follow, is_at_edge, scroll_to_edge};
pub use frame::LogFrame;
pub use save::save_text;

#[cfg(test)]
mod tests;
