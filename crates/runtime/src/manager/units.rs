use firemage_trace_context::{Operation, Unit, operation_result};
use firemage_wire::{Vm, VmSpec};

use crate::Runtime;

impl Runtime {
    /// Defines a VM from `spec`: one `vm.create` unit.
    pub async fn define(&self, owner: &str, spec: VmSpec) -> anyhow::Result<Vm> {
        operation_result(Operation::VmCreate, self.define_spec(owner, spec)).await
    }

    /// Deletes a stopped VM and its files, and its snapshots when asked: one `vm.delete` unit.
    pub async fn delete_with_snapshots(
        &self,
        owner: &str,
        id: &str,
        snapshots: bool,
    ) -> anyhow::Result<()> {
        Unit::new(Operation::VmDelete)
            .with_vm(id)
            .run_result(self.remove_vm(owner, id, snapshots))
            .await
    }
}
