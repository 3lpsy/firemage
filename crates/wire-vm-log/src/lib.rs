//! Wire types of the per-VM event log.
mod level;
mod query;
mod record;
mod source;
mod vm_id;

pub use level::VmLogLevel;
pub use query::{
    VM_LOG_DEFAULT_LIMIT, VM_LOG_MAX_LIMIT, VM_LOG_MAX_SEARCH, VmLogFilter, VmLogOrder, VmLogQuery,
};
pub use record::{VmLogClear, VmLogPage, VmLogRecord, VmLogSummary};
pub use source::VmLogSource;
pub use vm_id::VmId;

#[cfg(test)]
mod tests;
