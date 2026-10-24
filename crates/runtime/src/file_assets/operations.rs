use crate::Runtime;
use firemage_wire::{FileAsset, FileAssetImport, FileAssetReplace, FileAssetUpload};

impl Runtime {
    pub async fn delete_file_asset(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        self.spawn_operation(async move { runtime.delete_file_asset_owned(&owner, &id).await })?
            .await?
    }

    pub async fn upload_file_asset(
        &self,
        owner: &str,
        input: FileAssetUpload,
        bytes: impl AsRef<[u8]> + Send + 'static,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner) = (self.clone(), owner.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        crate::spawn_operation(async move {
            runtime.upload_file_asset_owned(&owner, input, bytes).await
        })
        .await?
    }

    pub async fn import_file_asset(
        &self,
        owner: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner) = (self.clone(), owner.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        crate::spawn_operation(async move { runtime.import_file_asset_owned(&owner, input).await })
            .await?
    }

    pub(super) async fn replace_file_asset_if_match(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        bytes: impl AsRef<[u8]> + Send + 'static,
        expected_sha256: Option<&str>,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner, id, expected) = (
            self.clone(),
            owner.to_owned(),
            id.to_owned(),
            expected_sha256.map(str::to_owned),
        );
        // Publication and its catalog lock outlive a disconnected caller.
        crate::spawn_operation(async move {
            runtime
                .replace_file_asset_if_match_owned(&owner, &id, input, bytes, expected.as_deref())
                .await
        })
        .await?
    }

    pub async fn replace_file_asset_from_url(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        crate::spawn_operation(async move {
            runtime
                .replace_file_asset_from_url_owned(&owner, &id, input)
                .await
        })
        .await?
    }
}
