use crate::backend::Backend;
use firemage_wire::{FileAsset, FileAssetGitImport, FileAssetSourceUpdate};

impl Backend {
    pub async fn import_git_asset(&self, input: FileAssetGitImport) -> anyhow::Result<FileAsset> {
        input.validate()?;
        match self {
            Self::Remote(client) => client.import_git_asset(&input).await,
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .import_git_asset(&direct.owner, input)
                    .await?;
                direct.record("asset.import", &asset.id).await?;
                Ok(asset)
            }
        }
    }

    pub async fn refresh_file_asset(&self, id: &str) -> anyhow::Result<FileAsset> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.refresh_file_asset(id).await,
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .refresh_file_asset(&direct.owner, id)
                    .await?;
                direct.record("asset.refresh", &asset.id).await?;
                Ok(asset)
            }
        }
    }

    pub async fn update_file_asset_source(
        &self,
        id: &str,
        input: FileAssetSourceUpdate,
    ) -> anyhow::Result<FileAsset> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.update_file_asset_source(id, &input).await,
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .update_file_asset_source(&direct.owner, id, input)
                    .await?;
                direct.record("asset.replace", &asset.id).await?;
                Ok(asset)
            }
        }
    }
}
