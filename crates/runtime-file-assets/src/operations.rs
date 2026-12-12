use crate::FileAssets;
use firemage_trace_context::{Operation, operation_result};
use firemage_wire::{FileAsset, FileAssetImport};

impl FileAssets<'_> {
    pub async fn delete_file_asset(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let (host, owner, id) = (self.host.owned(), owner.to_owned(), id.to_owned());
        firemage_runtime_host::spawn_admitted(self.host, async move {
            FileAssets::new(&*host)
                .delete_file_asset_owned(&owner, &id)
                .await
        })?
        .await?
    }

    pub async fn import_file_asset(
        &self,
        owner: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        let (host, owner) = (self.host.owned(), owner.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        firemage_runtime_host::spawn_operation(async move {
            let assets = FileAssets::new(&*host);
            let import = assets.import_file_asset_owned(&owner, input);
            operation_result(Operation::AssetImport, import).await
        })
        .await?
    }

    pub async fn replace_file_asset_from_url(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        let (host, owner, id) = (self.host.owned(), owner.to_owned(), id.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        firemage_runtime_host::spawn_operation(async move {
            let assets = FileAssets::new(&*host);
            let replace = assets.replace_file_asset_from_url_owned(&owner, &id, input);
            operation_result(Operation::AssetImport, replace).await
        })
        .await?
    }
}
