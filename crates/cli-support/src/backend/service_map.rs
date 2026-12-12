use crate::backend::Backend;
use firemage_wire::{
    CatalogServiceMap, ServiceAttachments, ServiceMapCreate, ServiceMapStatus, ServiceMapUpdate, Vm,
};

impl Backend {
    pub async fn service_maps(&self) -> anyhow::Result<Vec<CatalogServiceMap>> {
        match self {
            Self::Remote(client) => client.service_maps().await,
            Self::Direct(direct) => direct.runtime().service_maps(&direct.owner).await,
        }
    }
    pub async fn service_map(&self, id: &str) -> anyhow::Result<CatalogServiceMap> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.service_map(id).await,
            Self::Direct(direct) => direct.runtime().service_map(&direct.owner, id).await,
        }
    }
    pub async fn service_map_status(&self, id: &str) -> anyhow::Result<ServiceMapStatus> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.service_map_status(id).await,
            Self::Direct(direct) => direct.runtime().service_map_status(&direct.owner, id).await,
        }
    }
    pub async fn create_service_map(
        &self,
        input: ServiceMapCreate,
    ) -> anyhow::Result<CatalogServiceMap> {
        match self {
            Self::Remote(client) => client.create_service_map(&input).await,
            Self::Direct(direct) => {
                let map = direct
                    .runtime()
                    .create_service_map(&direct.owner, input)
                    .await?;
                direct.record("service-map.create", &map.id).await?;
                Ok(map)
            }
        }
    }
    pub async fn update_service_map(
        &self,
        id: &str,
        input: ServiceMapUpdate,
    ) -> anyhow::Result<CatalogServiceMap> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.update_service_map(id, &input).await,
            Self::Direct(direct) => {
                let map = direct
                    .runtime()
                    .update_service_map(&direct.owner, id, input)
                    .await?;
                direct.record("service-map.update", id).await?;
                Ok(map)
            }
        }
    }
    pub async fn delete_service_map(&self, id: &str, revision: u64) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.delete_service_map(id, revision).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_service_map(&direct.owner, id, revision)
                    .await?;
                direct.record("service-map.delete", id).await
            }
        }
    }
    pub async fn assign_services(&self, vm: &str, input: ServiceAttachments) -> anyhow::Result<Vm> {
        let id = crate::resolve::vm(self, vm).await?;
        match self {
            Self::Remote(client) => client.assign_services(&id, &input).await,
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .assign_services(&direct.owner, &id, input)
                    .await?;
                direct.record("vm.services", &id).await?;
                Ok(vm)
            }
        }
    }
}
