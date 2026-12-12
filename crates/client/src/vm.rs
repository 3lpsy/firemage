use firemage_wire::{Vm, VmSpec, VmUpdateStatus};

impl super::Client {
    pub async fn set_vm_monitoring(
        &self,
        id: &str,
        monitoring: &firemage_wire::MonitoringSpec,
    ) -> anyhow::Result<Vm> {
        firemage_wire::ensure_asset_id(id)?;
        self.request(
            "PATCH",
            &format!("/v1/vms/{id}/monitoring"),
            Some(monitoring),
        )
        .await
    }

    pub async fn vm_update_status(&self, id: &str) -> anyhow::Result<VmUpdateStatus> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/vms/{id}/update-status")).await
    }

    pub async fn update_vm(
        &self,
        id: &str,
        spec: &VmSpec,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        firemage_wire::ensure_asset_id(id)?;
        let mut request = self.authenticated_request("PUT", &format!("/v1/vms/{id}"))?;
        if let Some(revision) = revision {
            request = request.header(reqwest::header::IF_MATCH, format!("\"{revision}\""));
        }
        super::response_json(request.json(spec)).await
    }

    /// Rebuilds a stopped Persistent VM's root disk; `revision` guards the saved spec.
    pub async fn rebuild_vm(
        &self,
        id: &str,
        rootfs: Option<firemage_wire::Asset>,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        firemage_wire::ensure_asset_id(id)?;
        let mut request = self.authenticated_request("POST", &format!("/v1/vms/{id}/actions"))?;
        if let Some(revision) = revision {
            request = request.header(reqwest::header::IF_MATCH, format!("\"{revision}\""));
        }
        super::response_json(request.json(&firemage_wire::VmAction::Rebuild {
            rootfs,
            start: false,
        }))
        .await
    }

    pub async fn volumes(&self, id: &str) -> anyhow::Result<Vec<firemage_wire::VolumeView>> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/vms/{id}/volumes")).await
    }

    pub async fn delete_volume(&self, id: &str, name: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        firemage_wire::ensure_volume_name(name)?;
        self.delete(&format!("/v1/vms/{id}/volumes/{name}")).await?;
        Ok(())
    }
}
