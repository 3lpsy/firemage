//! Routes tracing events tied to a VM into a per-VM sink.
mod fields;
mod filter;
mod layer;
mod macros;
mod sink;
mod target;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use fields::{OPT_OUT_FIELD, SOURCE_FIELD, VM_FIELD};
pub use filter::VmScopeFilter;
pub use firemage_wire_vm_log::VmLogSource;
pub use layer::{VmLogLayer, layer};
pub use sink::{VmLogSink, attach, detach};
pub use target::source_for_target;

#[doc(hidden)]
pub use tracing as __tracing;

#[cfg(test)]
mod tests;
