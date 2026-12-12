use crate::backend::Backend;
use firemage_wire::{AssetAttachment, AttachmentView, Vm};

impl Backend {
    pub async fn attachments(&self, id: &str) -> anyhow::Result<Vec<AttachmentView>> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/attachments")).await,
            Self::Direct(direct) => direct.runtime().attachments(&direct.owner, id).await,
        }
    }
    /// Remote: read the spec, edit, PUT. Direct: the runtime does the same in one call.
    pub async fn edit_attachments(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Vec<AssetAttachment>) -> anyhow::Result<()>,
    ) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(_) => {
                let mut vm = self.vm(id).await?;
                edit(&mut vm.spec.attachments)?;
                self.update(id, vm.spec).await
            }
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .edit_attachments(&direct.owner, id, edit)
                    .await?;
                direct.record("vm.update", id).await?;
                Ok(vm)
            }
        }
    }
}
