use firemage_wire_vm_log::{VmId, VmLogRecord};
use std::sync::Arc;

/// What live tails hear about: a stored record, a clear, or the VM's deletion.
#[derive(Debug, Clone)]
pub enum VmLogNotice {
    Record(VmId, Arc<VmLogRecord>),
    Cleared(VmId),
    Purged(VmId),
}

impl VmLogNotice {
    pub fn vm(&self) -> &VmId {
        match self {
            Self::Record(vm, _) | Self::Cleared(vm) | Self::Purged(vm) => vm,
        }
    }
}
