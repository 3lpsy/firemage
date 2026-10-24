use crate::Runtime;
use firemage_wire::{IdentityBindingInput, IdentityPurpose, VmSpec};

impl Runtime {
    pub(crate) async fn ensure_credential_binding_prerequisites(
        &self,
        vm: &firemage_orm::vms::Model,
        bindings: &[IdentityBindingInput],
    ) -> anyhow::Result<()> {
        if !bindings.iter().any(|binding| binding.enabled) {
            return Ok(());
        }
        self.credential_worker_identity()?;
        let spec: VmSpec = serde_json::from_str(&vm.spec)?;
        let broker = firemage_network_types::CREDENTIAL_BROKER_PORT;
        if let Some(policy) = self.configured_egress(&vm.owner_id, &spec).await? {
            anyhow::ensure!(
                !policy.ports().contains(&broker),
                "port 39022 is reserved for managed credentials; change the conflicting egress listener before granting access"
            );
        }
        if let Some(row) = firemage_queries::hardware_row(&self.db, &vm.id).await? {
            let endpoints: firemage_wire::HardwareEndpoints = serde_json::from_str(&row.endpoints)?;
            anyhow::ensure!(
                endpoints.ports().all(|port| port != broker),
                "this VM has a hardware reservation on credential broker port 39022; remove the conflicting hardware reservation before granting credential access"
            );
        }
        anyhow::ensure!(
            spec.socket.is_none() && spec.network.is_some(),
            "managed credentials require a VM with a managed network"
        );
        if bindings
            .iter()
            .any(|binding| binding.enabled && binding.purpose != IdentityPurpose::HttpsClient)
        {
            anyhow::ensure!(
                spec.is_provisioned(),
                "SSH and Git credentials require the guest agent. Enable guest_agent in the VM settings, then start or restart the VM"
            );
            anyhow::ensure!(
                vm.state != "running" || self.is_managed_control_boot(vm),
                "restart this VM with the current Firemage guest agent before granting SSH or Git access"
            );
        }
        Ok(())
    }
}
