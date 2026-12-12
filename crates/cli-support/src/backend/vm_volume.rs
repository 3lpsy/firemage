use crate::backend::Backend;
use firemage_wire::{Asset, Vm, VolumeView};

impl Backend {
    pub async fn rebuild_vm(
        &self,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => client.rebuild_vm(id, rootfs, revision).await,
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .rebuild_vm(&direct.owner, id, rootfs, revision)
                    .await?;
                direct.record("vm.rebuild", id).await?;
                Ok(vm)
            }
        }
    }
    pub async fn volumes(&self, id: &str) -> anyhow::Result<Vec<VolumeView>> {
        match self {
            Self::Remote(client) => client.volumes(id).await,
            Self::Direct(direct) => direct.runtime().volumes(&direct.owner, id).await,
        }
    }
    pub async fn delete_volume(&self, id: &str, name: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.delete_volume(id, name).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_volume(&direct.owner, id, name)
                    .await?;
                direct.record("vm.volume.delete", id).await
            }
        }
    }
}
