use crate::Runtime;
use firemage_wire::{AssetAttachment, AttachmentView, Vm, VmSpec};

impl Runtime {
    /// Every guest file a VM receives: assets by alias, secrets by name, inline boot files.
    pub async fn attachments(&self, owner: &str, id: &str) -> anyhow::Result<Vec<AttachmentView>> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let _guard = self.lock("file-assets").await;
        let mut entries = Vec::new();
        if let Some(asset_id) = &spec.userdata_asset {
            let asset = firemage_queries::file_asset(&self.db, owner, asset_id).await?;
            entries.push(AttachmentView {
                attachment_id: None,
                refresh: Some(spec.userdata_asset_refresh),
                install: None,
                directory_mode: None,
                kind: "Userdata".into(),
                name: asset.alias,
                destination: "/firemage/input/user-data".into(),
                uid: 0,
                gid: 0,
                mode: 0o600,
            });
        }
        for file in spec.attachments {
            let asset = firemage_queries::file_asset(&self.db, owner, &file.asset_id).await?;
            entries.push(AttachmentView {
                attachment_id: file.attachment_id,
                refresh: Some(file.refresh),
                install: Some(file.install),
                directory_mode: Some(file.directory_mode),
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
                attachment_id: None,
                refresh: None,
                install: None,
                directory_mode: None,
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
                attachment_id: None,
                refresh: None,
                install: None,
                directory_mode: None,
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
        let revision = firemage_wire::vm_spec_revision(&spec)?;
        edit(&mut spec.attachments)?;
        self.update_if_match(owner, id, spec, Some(&revision)).await
    }
}

#[cfg(test)]
#[path = "tests/attachment_edit_tests.rs"]
mod tests;
