mod edit;
mod egress;
mod entry;
mod interpolate;
mod load;
mod plan;
mod read;
mod schema;
mod secrets;
mod validate;
mod vm;
pub use edit::*;
pub use egress::{PolicySource, read_policy_file};
pub use entry::{Entry, RelPath};
/// The shared wire shapes under the names the on-disk schema has always used.
pub use firemage_wire::{ManifestOutput as Output, ManifestPolicy as PolicyEntry};
pub use interpolate::{escape, interpolate, interpolate_toml, with_variables};
pub use load::*;
pub use plan::*;
pub use schema::*;
pub use secrets::{SecretEntry, read_secrets_file};
pub use vm::{ResolvedVm, VmConfig, VmEntry};

#[cfg(test)]
mod tests;
