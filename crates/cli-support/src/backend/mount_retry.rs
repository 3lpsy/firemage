use crate::backend::Backend;
use firemage_wire::{MountRetryOperation, MountRetryRequest};

impl Backend {
    pub async fn retry_mount(&self, vm: &str, mount: &str) -> anyhow::Result<MountRetryOperation> {
        let id = crate::resolve::vm(self, vm).await?;
        firemage_wire::ensure_asset_id(mount)?;
        let input = MountRetryRequest::default();
        match self {
            Self::Remote(client) => {
                client
                    .post(&format!("/v1/vms/{id}/mounts/{mount}/retry"), &input)
                    .await
            }
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .retry_mount(&direct.owner, &id, mount, input)
                    .await?;
                direct.record("vm.mount.retry", &id).await?;
                Ok(result)
            }
        }
    }
    pub async fn mount_diagnostics(
        &self,
        vm: &str,
        mount: &str,
    ) -> anyhow::Result<firemage_mount_types::MountDiagnostics> {
        let id = crate::resolve::vm(self, vm).await?;
        firemage_wire::ensure_asset_id(mount)?;
        match self {
            Self::Remote(client) => {
                client
                    .get(&format!("/v1/vms/{id}/mounts/{mount}/diagnostics"))
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .vm_mount_diagnostics(&direct.owner, &id, mount)
                    .await
            }
        }
    }
}
