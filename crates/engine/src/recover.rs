use crate::Engine;
use firemage_runtime::Runtime;

impl Engine {
    /// Reconciles egress listeners and network captures for VMs that survived a previous process.
    pub async fn recover_egress(&self) -> anyhow::Result<()> {
        self.runtime.recover_egress().await?;
        self.runtime.recover_captures().await
    }
    /// One refresh pass over every VM, each under its own lock.
    pub async fn refresh_all(&self) {
        refresh_all(&self.runtime).await
    }
}

/// Refreshes every VM record from its VMM; errors are per VM and never abort the pass.
pub async fn refresh_all(runtime: &Runtime) {
    if let Ok(rows) = firemage_queries::vms(&runtime.db, None).await {
        for row in rows {
            let _guard = runtime.lock(&row.id).await;
            if let Ok(current) = firemage_queries::vm(&runtime.db, &row.owner_id, &row.id).await {
                let _ = runtime.refresh(current).await;
            }
        }
    }
}
