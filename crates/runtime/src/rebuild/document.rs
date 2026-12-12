use crate::{ImportOptions, Runtime};
use firemage_wire::VmSpec;

impl Runtime {
    /// With `options.rebuild`, rebuilds existing VM `id`'s root disk from `spec` when the
    /// document names a different root image, so the edit that follows converges only the
    /// rest. Returns whether it rebuilt; `revision` guards the rebuild like an `If-Match`.
    pub(crate) async fn rebuild_for_document(
        &self,
        owner: &str,
        id: &str,
        spec: &VmSpec,
        options: ImportOptions,
        revision: Option<&str>,
    ) -> anyhow::Result<bool> {
        if !options.rebuild || spec.rootfs.is_none() {
            return Ok(false);
        }
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let stored: VmSpec = serde_json::from_str(&row.spec)?;
        if stored.kind().is_job()
            || !stored.is_rootfs_replaced(spec)
            || !self.directory(id).join("rootfs.ext4").try_exists()?
        {
            return Ok(false);
        }
        self.rebuild_vm(owner, id, spec.rootfs.clone(), revision)
            .await?;
        Ok(true)
    }
}
