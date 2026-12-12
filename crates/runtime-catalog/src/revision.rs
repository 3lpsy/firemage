use firemage_outbound::ConnectionAuthorizer;
use firemage_queries::DatabaseConnection;
use firemage_runtime_host::Core;

/// Refuses a transfer once the catalog source it was captured from has changed.
pub struct CatalogResourceRevision {
    db: DatabaseConnection,
    kind: firemage_wire::ResourceSourceKind,
    id: String,
    expected: Option<firemage_orm::resource_sources::Model>,
}
impl CatalogResourceRevision {
    pub async fn capture(
        host: &dyn Core,
        kind: firemage_wire::ResourceSourceKind,
        id: &str,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            db: host.db().clone(),
            kind,
            id: id.into(),
            expected: firemage_queries::resource_source(host.db(), kind, id).await?,
        })
    }
    pub fn expected(&self) -> Option<&firemage_orm::resource_sources::Model> {
        self.expected.as_ref()
    }
}
#[async_trait::async_trait]
impl ConnectionAuthorizer for CatalogResourceRevision {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        let current = firemage_queries::resource_source(&self.db, self.kind, &self.id).await?;
        firemage_errors::ensure_state!(
            current == self.expected,
            "catalog source changed during transfer"
        );
        Ok(())
    }
}
