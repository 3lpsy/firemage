use crate::backend::Backend;
use firemage_wire::{CatalogMount, MountDefinition, MountUpdate};
impl Backend {
    pub async fn catalog_mounts(&self) -> anyhow::Result<Vec<CatalogMount>> {
        match self {
            Self::Remote(c) => c.get("/v1/mounts").await,
            Self::Direct(d) => d.runtime().catalog_mounts(&d.owner).await,
        }
    }
    pub async fn catalog_mount(&self, id: &str) -> anyhow::Result<CatalogMount> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => c.get(&format!("/v1/mounts/{id}")).await,
            Self::Direct(d) => d.runtime().catalog_mount(&d.owner, id).await,
        }
    }
    pub async fn create_mount(&self, input: MountDefinition) -> anyhow::Result<CatalogMount> {
        match self {
            Self::Remote(c) => c.post("/v1/mounts", &input).await,
            Self::Direct(d) => {
                let row = d.runtime().create_mount(&d.owner, input).await?;
                d.record("mount.create", &row.id).await?;
                d.runtime().mount_view(&d.owner, row).await
            }
        }
    }
    pub async fn update_mount(&self, id: &str, input: MountUpdate) -> anyhow::Result<CatalogMount> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => {
                c.request("PUT", &format!("/v1/mounts/{id}"), Some(&input))
                    .await
            }
            Self::Direct(d) => {
                let row = d.runtime().update_mount(&d.owner, id, input).await?;
                d.record("mount.update", id).await?;
                d.runtime().mount_view(&d.owner, row).await
            }
        }
    }
    pub async fn delete_mount(&self, id: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => {
                c.delete(&format!("/v1/mounts/{id}")).await?;
            }
            Self::Direct(d) => {
                d.runtime().delete_mount(&d.owner, id).await?;
                d.record("mount.delete", id).await?;
            }
        }
        Ok(())
    }
}
