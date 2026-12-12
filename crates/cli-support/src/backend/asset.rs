use crate::backend::Backend;
use firemage_wire::{
    FileAsset, FileAssetAlias, FileAssetImport, FileAssetLimits, FileAssetReplace, FileAssetUpload,
};

fn query(path: &str, pairs: &[(&str, &str)]) -> anyhow::Result<String> {
    let mut url = reqwest::Url::parse("http://localhost/")?;
    url.set_path(path);
    url.query_pairs_mut().extend_pairs(pairs);
    Ok(format!(
        "{}?{}",
        url.path(),
        url.query().unwrap_or_default()
    ))
}

impl Backend {
    pub async fn asset_max_bytes(&self) -> anyhow::Result<u64> {
        match self {
            Self::Remote(client) => Ok(client
                .get::<FileAssetLimits>("/v1/assets/limits")
                .await?
                .max_bytes),
            Self::Direct(direct) => Ok(direct.runtime().config.asset_max_bytes()),
        }
    }
    pub async fn file_assets(&self) -> anyhow::Result<Vec<FileAsset>> {
        match self {
            Self::Remote(client) => client.get("/v1/assets").await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .assets()
                    .refresh_file_assets(&direct.owner)
                    .await
            }
        }
    }
    pub async fn file_asset(&self, id: &str) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(_) => self
                .file_assets()
                .await?
                .into_iter()
                .find(|asset| asset.id == id)
                .ok_or_else(|| anyhow::anyhow!("asset not found")),
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .assets()
                    .file_asset(&direct.owner, id)
                    .await
            }
        }
    }
    pub async fn upload_file_asset(
        &self,
        input: FileAssetUpload,
        bytes: Vec<u8>,
    ) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(client) => {
                let path = query(
                    "/v1/assets",
                    &[("alias", &input.alias), ("filename", &input.filename)],
                )?;
                client.post_bytes(&path, bytes).await
            }
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .upload_file_asset(&direct.owner, input, bytes)
                    .await?;
                direct.record("asset.upload", &asset.id).await?;
                Ok(asset)
            }
        }
    }
    pub async fn import_file_asset(&self, input: FileAssetImport) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(client) => client.post("/v1/assets/import", &input).await,
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .import_file_asset(&direct.owner, input)
                    .await?;
                direct.record("asset.import", &asset.id).await?;
                Ok(asset)
            }
        }
    }
    pub async fn replace_file_asset(
        &self,
        id: &str,
        input: FileAssetReplace,
        bytes: Vec<u8>,
    ) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(client) => {
                let pairs: Vec<(&str, &str)> = input
                    .filename
                    .iter()
                    .map(|name| ("filename", name.as_str()))
                    .collect();
                let path = query(&format!("/v1/assets/{id}/content"), &pairs)?;
                client.put_bytes(&path, bytes).await
            }
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .replace_file_asset(&direct.owner, id, input, bytes)
                    .await?;
                direct.record("asset.replace", id).await?;
                Ok(asset)
            }
        }
    }
    /// Import-over: the server downloads and swaps the bytes of an existing asset in place.
    pub async fn replace_file_asset_import(
        &self,
        id: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/assets/{id}/import"), Some(&input))
                    .await
            }
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .replace_file_asset_from_url(&direct.owner, id, input)
                    .await?;
                direct.record("asset.replace", id).await?;
                Ok(asset)
            }
        }
    }
    pub async fn alias_file_asset(&self, id: &str, alias: String) -> anyhow::Result<FileAsset> {
        match self {
            Self::Remote(client) => {
                client
                    .request(
                        "PUT",
                        &format!("/v1/assets/{id}"),
                        Some(&FileAssetAlias { alias }),
                    )
                    .await
            }
            Self::Direct(direct) => {
                let asset = direct
                    .runtime()
                    .assets()
                    .alias_file_asset(&direct.owner, id, &alias)
                    .await?;
                direct.record("asset.alias", id).await?;
                Ok(asset)
            }
        }
    }
    pub async fn file_asset_content(&self, id: &str) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Remote(client) => {
                let limit = self.asset_max_bytes().await?;
                client
                    .get_bytes(&format!("/v1/assets/{id}/content"), limit)
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .assets()
                    .file_asset_content(&direct.owner, id)
                    .await
            }
        }
    }
    pub async fn delete_file_asset(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/assets/{id}")).await?;
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .assets()
                    .delete_file_asset(&direct.owner, id)
                    .await?;
                direct.record("asset.delete", id).await?;
            }
        }
        Ok(())
    }
}

impl Backend {
    pub async fn file_asset_source(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<firemage_wire::ResourceSourceView>> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/assets/{id}/source")).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .resource_source_view(
                        &direct.owner,
                        firemage_wire::ResourceSourceKind::FileAsset,
                        id,
                    )
                    .await
            }
        }
    }
}
