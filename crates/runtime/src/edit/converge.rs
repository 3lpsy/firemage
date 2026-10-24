use crate::Runtime;
use firemage_wire::{Vm, VmSpec};

/// A user save, a monitoring command that forces its field, or a manifest that writes
/// nothing when nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditMode {
    Save,
    Monitoring,
    Converge,
}

/// One edit: `fields` names what changed (none: a converge wrote nothing); `live` means the
/// VM was not stopped when its change applied.
#[derive(Debug)]
pub struct VmEdit {
    pub vm: Vm,
    pub fields: Vec<String>,
    pub live: bool,
}

impl Runtime {
    /// Applies `spec` to VM `id` only where it differs, under `update`'s locks. A change the
    /// VM's state cannot take fails with `VmUpdateDeferred` and saves nothing.
    pub async fn converge(&self, owner: &str, id: &str, spec: VmSpec) -> anyhow::Result<VmEdit> {
        self.edit_locked(owner, id, spec, None, EditMode::Converge)
            .await
    }
}
