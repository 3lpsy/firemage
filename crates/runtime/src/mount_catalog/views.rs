use crate::Runtime;
use firemage_wire::{CatalogMount, MountVmReference};

impl Runtime {
    pub async fn catalog_mounts(&self, owner: &str) -> anyhow::Result<Vec<CatalogMount>> {
        let mut mounts = Vec::new();
        for row in firemage_queries::mounts_available(&self.db, owner).await? {
            mounts.push(self.mount_view(owner, row).await?);
        }
        Ok(mounts)
    }
    pub async fn catalog_mount(&self, owner: &str, id: &str) -> anyhow::Result<CatalogMount> {
        self.mount_view(
            owner,
            firemage_queries::mount_for_use(&self.db, owner, id, false).await?,
        )
        .await
    }
    pub async fn mount_view(
        &self,
        viewer: &str,
        row: firemage_orm::mounts::Model,
    ) -> anyhow::Result<CatalogMount> {
        let mut attachments = Vec::new();
        for reference in firemage_queries::mount_references(&self.db, &row.id).await? {
            if viewer == row.owner_id
                || firemage_queries::vm(&self.db, viewer, &reference.vm_id)
                    .await
                    .is_ok()
            {
                attachments.push(MountVmReference {
                    vm_id: reference.vm_id,
                    guest_path: reference.guest_path,
                    direction: serde_json::from_str(&reference.direction)?,
                });
            }
        }
        let grants = if viewer == row.owner_id {
            firemage_queries::mount_grants(&self.db, viewer, &row.id).await?
        } else {
            Vec::new()
        };
        let can_write = firemage_queries::is_mount_writable(&self.db, viewer, &row.id).await?;
        Ok(CatalogMount {
            grants,
            can_write,
            id: row.id,
            owner_id: row.owner_id,
            revision: row.revision.try_into()?,
            definition: serde_json::from_str(&row.spec)?,
            attachments,
        })
    }
}
