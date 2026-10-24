use firemage_wire::{FileAsset, FileAssetGitImport, FileAssetSourceUpdate, FileAssetSourceView};

impl super::Client {
    pub async fn import_git_asset(&self, input: &FileAssetGitImport) -> anyhow::Result<FileAsset> {
        input.validate()?;
        self.post("/v1/assets/git", input).await
    }

    pub async fn refresh_file_asset(&self, id: &str) -> anyhow::Result<FileAsset> {
        firemage_wire::ensure_asset_id(id)?;
        self.request(
            "POST",
            &format!("/v1/assets/{id}/refresh"),
            None::<&serde_json::Value>,
        )
        .await
    }

    pub async fn file_asset_source(&self, id: &str) -> anyhow::Result<Option<FileAssetSourceView>> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/assets/{id}/source")).await
    }

    pub async fn update_file_asset_source(
        &self,
        id: &str,
        input: &FileAssetSourceUpdate,
    ) -> anyhow::Result<FileAsset> {
        firemage_wire::ensure_asset_id(id)?;
        input.connection.validate()?;
        input.auth.validate()?;
        self.request("PUT", &format!("/v1/assets/{id}/source"), Some(input))
            .await
    }
}
