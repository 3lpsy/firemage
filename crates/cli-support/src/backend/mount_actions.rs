use crate::backend::Backend;
use firemage_wire::{MountAttachments, MountGrant};
use serde_json::Value;

impl Backend {
    pub async fn mount_status(&self, id: &str) -> anyhow::Result<Value> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => c.get(&format!("/v1/mounts/{id}/status")).await,
            Self::Direct(d) => Ok(serde_json::to_value(
                d.runtime().mount_worker_status(&d.owner, id).await?,
            )?),
        }
    }
    pub async fn mount_grant(&self, id: &str, input: MountGrant) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        firemage_wire::ensure_asset_id(&input.user_id)?;
        match self {
            Self::Remote(c) => {
                c.request_empty("PUT", &format!("/v1/mounts/{id}/grants"), &input)
                    .await
            }
            Self::Direct(d) => {
                d.runtime().grant_mount(&d.owner, id, &input).await?;
                d.record("mount.grant", id).await
            }
        }
    }
    pub async fn mount_revoke(&self, id: &str, user: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        firemage_wire::ensure_asset_id(user)?;
        match self {
            Self::Remote(c) => {
                c.delete(&format!("/v1/mounts/{id}/grants/{user}")).await?;
                Ok(())
            }
            Self::Direct(d) => {
                d.runtime().revoke_mount(&d.owner, id, user).await?;
                d.record("mount.revoke", id).await
            }
        }
    }
    pub async fn mount_assign(
        &self,
        vm: &str,
        input: MountAttachments,
    ) -> anyhow::Result<firemage_wire::Vm> {
        let id = crate::resolve::vm(self, vm).await?;
        match self {
            Self::Remote(c) => {
                c.request("PUT", &format!("/v1/vms/{id}/mounts"), Some(&input))
                    .await
            }
            Self::Direct(d) => {
                let vm = d.runtime().assign_mounts(&d.owner, &id, input).await?;
                d.record("vm.mounts", &id).await?;
                Ok(vm)
            }
        }
    }
}
