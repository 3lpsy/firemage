use crate::Runtime;
use firemage_wire::{ServiceEventFilter, ServiceEventPage};
impl Runtime {
    pub async fn service_events(
        &self,
        owner: &str,
        id: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        firemage_queries::service_events(&self.db, owner, Some(id), filter).await
    }
    pub async fn vm_service_events(
        &self,
        owner: &str,
        vm: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        firemage_queries::vm(&self.db, owner, vm).await?;
        let mut filter = filter.clone();
        filter.vm = Some(vm.into());
        firemage_queries::service_events(&self.db, owner, None, &filter).await
    }
    pub async fn clear_service_events(&self, owner: &str, id: &str) -> anyhow::Result<u64> {
        let _configuration = self.lock(&format!("service-map:{id}")).await;
        firemage_queries::service_map(&self.db, owner, id).await?;
        firemage_errors::ensure_state!(
            !self.services.maps.lock().await.contains_key(id),
            "disable the service map before clearing its events"
        );
        firemage_queries::clear_service_events(&self.db, owner, id).await
    }
}
