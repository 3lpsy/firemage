use crate::Runtime;
use firemage_outbound::ConnectionAuthorizer;

pub(crate) struct VmResourceRevision {
    runtime: Runtime,
    owner: String,
    id: String,
    spec: String,
}
impl VmResourceRevision {
    pub(crate) fn new(runtime: &Runtime, row: &firemage_orm::vms::Model) -> Self {
        Self {
            runtime: runtime.clone(),
            owner: row.owner_id.clone(),
            id: row.id.clone(),
            spec: row.spec.clone(),
        }
    }
}
#[async_trait::async_trait]
impl ConnectionAuthorizer for VmResourceRevision {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        let row = firemage_queries::vm(&self.runtime.db, &self.owner, &self.id).await?;
        firemage_errors::ensure_state!(
            row.spec == self.spec,
            "VM source changed during resource transfer"
        );
        Ok(())
    }
}
