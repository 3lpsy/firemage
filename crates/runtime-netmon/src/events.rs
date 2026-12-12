use crate::Netmon;
use firemage_queries::NetworkEventPage;
use firemage_wire::{NetworkEventFilter, NetworkEventList, VmSpec};

impl Netmon<'_> {
    /// Shared owner/run validation; a Job with no runs has no event scope yet.
    async fn event_filter(
        &self,
        owner: &str,
        id: &str,
        filter: &NetworkEventFilter,
    ) -> anyhow::Result<Option<NetworkEventFilter>> {
        filter.validate()?;
        let row = firemage_queries::vm(self.host.db(), owner, id).await?;
        let mut filter = filter.clone();
        filter.run = self.scope(&row, filter.run.as_deref()).await?;
        if filter.run.is_none() && serde_json::from_str::<VmSpec>(&row.spec)?.kind().is_job() {
            return Ok(None);
        }
        Ok(Some(filter))
    }

    pub async fn network_events(
        &self,
        owner: &str,
        id: &str,
        filter: &NetworkEventFilter,
    ) -> anyhow::Result<NetworkEventList> {
        let Some(filter) = self.event_filter(owner, id, filter).await? else {
            return Ok(NetworkEventList::default());
        };
        firemage_queries::network_events(self.host.db(), owner, id, &filter).await
    }

    /// Export page with the same admission and cursor semantics, without list totals.
    pub async fn network_event_page(
        &self,
        owner: &str,
        id: &str,
        filter: &NetworkEventFilter,
    ) -> anyhow::Result<NetworkEventPage> {
        let Some(filter) = self.event_filter(owner, id, filter).await? else {
            return Ok(NetworkEventPage::default());
        };
        firemage_queries::network_event_page(self.host.db(), owner, id, &filter).await
    }
}
