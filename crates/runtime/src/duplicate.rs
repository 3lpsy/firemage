use crate::Runtime;
use firemage_wire::{NetworkAttachment, Vm, VmSpec};

impl Runtime {
    pub async fn duplicate_vm(&self, owner: &str, id: &str, name: &str) -> anyhow::Result<Vm> {
        firemage_wire::ensure_name(name)?;
        // Lock order is egress-catalog before VM, so release the source before `define`.
        let row = {
            let _source = self.lock(id).await;
            firemage_queries::vm(&self.db, owner, id).await?
        };
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_valid!(
            spec.socket.is_none(),
            "external socket VMs cannot be duplicated; create a managed definition instead"
        );
        spec.name = name.into();
        // A published route has one VM target; duplication must not steal its listener.
        spec.services.clear();
        // `define` assigns a fresh address and MAC under the network lock.
        if let Some(network) = spec.network.take() {
            spec.network = Some(NetworkAttachment::unassigned(network.network));
        }
        let unit =
            firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmDuplicate);
        unit.with_vm(id).run_result(self.define(owner, spec)).await
    }
}

#[cfg(test)]
mod tests;
