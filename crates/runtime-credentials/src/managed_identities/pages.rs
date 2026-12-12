use crate::CredentialRuntime;
use firemage_wire::*;

impl CredentialRuntime {
    pub async fn managed_identity_page(
        &self,
        owner: &str,
        query: &PageQuery,
        purpose: Option<IdentityPurpose>,
    ) -> anyhow::Result<Page<ManagedIdentity>> {
        let page =
            firemage_queries::managed_identity_page(self.db(), owner, query, purpose).await?;
        let overview = firemage_queries::identity_overview(self.db(), owner).await?;
        let mut items = Vec::with_capacity(page.items.len());
        for row in page.items {
            items.push(self.identity_view(row, &overview).await?);
        }
        Ok(Page::new(items, page.total, page.resource_total, query))
    }

    pub async fn server_trust_page(
        &self,
        owner: &str,
        query: &PageQuery,
        kind: Option<&str>,
    ) -> anyhow::Result<Page<ServerTrust>> {
        let page = firemage_queries::server_trust_page(self.db(), owner, query, kind).await?;
        let mut items = Vec::with_capacity(page.items.len());
        for row in page.items {
            items.push(self.server_trust_view(row).await?);
        }
        Ok(Page::new(items, page.total, page.resource_total, query))
    }

    pub async fn managed_identity_events(
        &self,
        owner: &str,
        query: &PageQuery,
        identity: Option<&str>,
        vm: Option<&str>,
        outcome: Option<&str>,
    ) -> anyhow::Result<Page<IdentityEvent>> {
        firemage_queries::identity_events_page(self.db(), owner, identity, vm, query, outcome).await
    }
}
