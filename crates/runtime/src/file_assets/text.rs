use crate::Runtime;
use firemage_wire::{
    FileAsset, FileAssetReplace, FileAssetText, FileAssetTextUpdate, NotEditable,
    TEXT_ASSET_MAX_BYTES, editable_text,
};

impl Runtime {
    /// Any asset in the owner's library; `text` is set only when it is editable text.
    /// The row size is checked before reading, so at most the cap plus one byte is read.
    pub async fn file_asset_text(&self, owner: &str, id: &str) -> anyhow::Result<FileAssetText> {
        let _guard = self.lock("file-assets").await;
        let asset = self.file_asset(owner, id).await?;
        anyhow::ensure!(
            asset.source_kind != firemage_wire::AssetSourceKind::Git,
            "Git directory assets cannot be edited as text"
        );
        if asset.size_bytes > TEXT_ASSET_MAX_BYTES {
            return Ok(FileAssetText {
                asset,
                text: None,
                reason: Some(NotEditable::TooLarge),
            });
        }
        let bytes = self
            .file_asset_bytes_locked(owner, id, TEXT_ASSET_MAX_BYTES)
            .await?;
        let (text, reason) = match editable_text(&bytes) {
            Ok(text) => (Some(text), None),
            Err(reason) => (None, Some(reason)),
        };
        Ok(FileAssetText {
            asset,
            text,
            reason,
        })
    }

    /// Saves edited text when the asset still has `expected_sha256`; otherwise a revision
    /// conflict. The replace guard and next-start rule are those of a file replace.
    pub async fn edit_file_asset_text(
        &self,
        owner: &str,
        id: &str,
        expected_sha256: &str,
        input: FileAssetTextUpdate,
    ) -> anyhow::Result<FileAsset> {
        let bytes = input.encode()?;
        self.replace_file_asset_if_match(
            owner,
            id,
            FileAssetReplace::default(),
            bytes,
            Some(expected_sha256),
        )
        .await
    }
}

#[cfg(test)]
#[path = "tests/text_tests.rs"]
mod tests;
