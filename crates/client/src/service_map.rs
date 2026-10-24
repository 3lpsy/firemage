use firemage_wire::{
    CatalogServiceMap, ServiceAttachments, ServiceMapCreate, ServiceMapStatus, ServiceMapUpdate, Vm,
};

impl super::Client {
    pub async fn service_maps(&self) -> anyhow::Result<Vec<CatalogServiceMap>> {
        self.get("/v1/service-maps").await
    }
    pub async fn service_map(&self, id: &str) -> anyhow::Result<CatalogServiceMap> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/service-maps/{id}")).await
    }
    pub async fn create_service_map(
        &self,
        input: &ServiceMapCreate,
    ) -> anyhow::Result<CatalogServiceMap> {
        self.post("/v1/service-maps", input).await
    }
    pub async fn update_service_map(
        &self,
        id: &str,
        input: &ServiceMapUpdate,
    ) -> anyhow::Result<CatalogServiceMap> {
        firemage_wire::ensure_asset_id(id)?;
        self.request("PUT", &format!("/v1/service-maps/{id}"), Some(input))
            .await
    }
    pub async fn delete_service_map(&self, id: &str, revision: u64) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        anyhow::ensure!(revision > 0, "service revision must be positive");
        self.delete(&format!("/v1/service-maps/{id}?revision={revision}"))
            .await?;
        Ok(())
    }
    pub async fn service_map_status(&self, id: &str) -> anyhow::Result<ServiceMapStatus> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/service-maps/{id}/status")).await
    }
    pub async fn assign_services(
        &self,
        vm: &str,
        input: &ServiceAttachments,
    ) -> anyhow::Result<Vm> {
        firemage_wire::ensure_asset_id(vm)?;
        self.request("PUT", &format!("/v1/vms/{vm}/services"), Some(input))
            .await
    }
}
