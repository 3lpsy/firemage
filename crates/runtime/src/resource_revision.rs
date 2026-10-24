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
        anyhow::ensure!(
            row.spec == self.spec,
            "VM source changed during resource transfer"
        );
        Ok(())
    }
}

pub(crate) struct CatalogResourceRevision {
    runtime: Runtime,
    kind: firemage_wire::ResourceSourceKind,
    id: String,
    expected: Option<firemage_orm::resource_sources::Model>,
}
impl CatalogResourceRevision {
    pub(crate) async fn capture(
        runtime: &Runtime,
        kind: firemage_wire::ResourceSourceKind,
        id: &str,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            runtime: runtime.clone(),
            kind,
            id: id.into(),
            expected: firemage_queries::resource_source(&runtime.db, kind, id).await?,
        })
    }
    pub(crate) fn expected(&self) -> Option<&firemage_orm::resource_sources::Model> {
        self.expected.as_ref()
    }
}
#[async_trait::async_trait]
impl ConnectionAuthorizer for CatalogResourceRevision {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        let current =
            firemage_queries::resource_source(&self.runtime.db, self.kind, &self.id).await?;
        anyhow::ensure!(
            current == self.expected,
            "catalog source changed during transfer"
        );
        Ok(())
    }
}
