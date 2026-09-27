mod edit;
mod load;
mod plan;
mod schema;
mod validate;
pub use edit::*;
/// The shared wire shapes under the names the on-disk schema has always used.
pub use firemage_wire::{ManifestOutput as Output, ManifestPolicy as PolicyEntry};
pub use load::*;
pub use plan::*;
pub use schema::*;

#[cfg(test)]
mod tests;
