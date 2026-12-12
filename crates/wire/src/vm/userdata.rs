use super::VmSpec;

/// Largest userdata script, inline or from an asset.
pub const USERDATA_MAX_BYTES: u64 = 4 * 1024 * 1024;

impl VmSpec {
    pub fn is_asset_refresh_required(&self) -> bool {
        self.userdata_asset_refresh == crate::AssetRefreshPolicy::OnStart
            || self
                .attachments
                .iter()
                .any(|attachment| attachment.refresh == crate::AssetRefreshPolicy::OnStart)
    }
    /// True when the seed carries a `user-data` script, inline or from an asset.
    pub fn is_userdata_configured(&self) -> bool {
        self.userdata.is_some() || self.userdata_asset.is_some()
    }
    /// Catalog asset IDs this VM reads: attachments, then the userdata asset.
    pub fn asset_ids(&self) -> impl Iterator<Item = &str> {
        self.attachments
            .iter()
            .map(|attachment| attachment.asset_id.as_str())
            .chain(self.userdata_asset.as_deref())
    }
    pub(super) fn ensure_userdata(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.userdata_asset.is_some() || self.userdata_asset_refresh.is_cached(),
            "userdata_asset_refresh requires userdata_asset"
        );
        firemage_errors::ensure_valid!(
            self.userdata
                .as_ref()
                .is_none_or(|data| data.len() as u64 <= USERDATA_MAX_BYTES),
            "userdata exceeds 4 MiB"
        );
        if let Some(id) = &self.userdata_asset {
            crate::ensure_asset_id(id)?;
            firemage_errors::ensure_valid!(
                self.userdata.is_none(),
                "choose inline userdata or a userdata asset, not both"
            );
        }
        Ok(())
    }
}

/// A userdata asset must be a UTF-8 script without NUL bytes, up to 4 MiB.
pub fn ensure_userdata_text(bytes: &[u8]) -> anyhow::Result<&str> {
    let error =
        || firemage_errors::invalid!("userdata must be UTF-8 text up to 4 MiB without NUL bytes");
    if bytes.len() as u64 > USERDATA_MAX_BYTES || bytes.contains(&0) {
        return Err(error());
    }
    std::str::from_utf8(bytes).map_err(|_| error())
}
