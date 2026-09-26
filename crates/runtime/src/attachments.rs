use crate::Runtime;
use firemage_wire::{AssetAttachment, AttachmentView, Vm, VmSpec};

impl Runtime {
    /// Every guest file a VM receives: assets by alias, secrets by name, inline boot files.
    pub async fn attachments(&self, owner: &str, id: &str) -> anyhow::Result<Vec<AttachmentView>> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let _guard = self.lock("file-assets").await;
        let mut entries = Vec::new();
        for file in spec.attachments {
            let asset = firemage_queries::file_asset(&self.db, owner, &file.asset_id).await?;
            entries.push(AttachmentView {
                kind: "Asset".into(),
                name: asset.alias,
                destination: file.destination,
                uid: file.uid,
                gid: file.gid,
                mode: file.mode,
            });
        }
        for file in spec.secret_attachments {
            entries.push(AttachmentView {
                kind: "Secret".into(),
                name: file.secret,
                destination: file.destination,
                uid: file.uid,
                gid: file.gid,
                mode: file.mode,
            });
        }
        for file in spec.files {
            entries.push(AttachmentView {
                kind: "Boot file".into(),
                name: file.path,
                destination: file.destination.unwrap_or_else(|| "Seed disk only".into()),
                uid: file.uid,
                gid: file.gid,
                mode: file.mode,
            });
        }
        Ok(entries)
    }
    /// Edits the asset attachments of a stopped VM in one `update`, so the spec is
    /// validated and stored exactly like a full definition replacement.
    pub async fn edit_attachments(
        &self,
        owner: &str,
        id: &str,
        edit: impl FnOnce(&mut Vec<AssetAttachment>) -> anyhow::Result<()>,
    ) -> anyhow::Result<Vm> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        edit(&mut spec.attachments)?;
        self.update(owner, id, spec).await
    }
}
