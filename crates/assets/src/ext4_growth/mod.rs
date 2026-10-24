mod grow;
mod inspect;

pub use grow::grow_ext4;
pub use inspect::{is_ext4_growth_required, lock_ext4_resize};

#[cfg(test)]
mod tests;
