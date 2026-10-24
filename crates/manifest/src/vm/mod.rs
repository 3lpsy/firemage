mod entry;
mod merge;
mod resolve;
mod typed;

pub use entry::{VmConfig, VmEntry};
pub use resolve::ResolvedVm;
pub(crate) use resolve::resolve;
pub(crate) use typed::type_configs;
