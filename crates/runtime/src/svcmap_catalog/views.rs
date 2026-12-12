use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_wire::{
    CatalogServiceMap, ServiceMapDefinition, ServiceMapStatus, ServiceRouteStatus, ServiceState,
};

impl Runtime {
    pub async fn service_maps(&self, owner: &str) -> anyhow::Result<Vec<CatalogServiceMap>> {
        let mut maps = Vec::new();
        for row in firemage_queries::service_maps(&self.db, owner).await? {
            maps.push(self.service_map(owner, &row.id).await?);
        }
        Ok(maps)
    }
    pub async fn service_map(&self, owner: &str, id: &str) -> anyhow::Result<CatalogServiceMap> {
        let row = firemage_queries::service_map(&self.db, owner, id).await?;
        Ok(CatalogServiceMap {
            id: row.id.clone(),
            owner_id: row.owner_id,
            revision: u64::try_from(row.revision)?,
            definition: serde_json::from_str(&row.spec)?,
            attachments: firemage_queries::service_map_references(&self.db, owner, id).await?,
            status: self.service_map_status(owner, id).await?,
        })
    }
    pub async fn service_map_status(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<ServiceMapStatus> {
        let row = firemage_queries::service_map(&self.db, owner, id).await?;
        let definition: ServiceMapDefinition = serde_json::from_str(&row.spec)?;
        let references = firemage_queries::service_map_references(&self.db, owner, id).await?;
        let mut error = self.services.errors.lock().await.get(id).cloned();
        let maps = self.services.maps.lock().await;
        let active = maps.get(id).filter(|map| {
            map.worker.is_running()
                && map
                    .session
                    .active
                    .load(std::sync::atomic::Ordering::Acquire)
        });
        if maps.contains_key(id) && active.is_none() {
            error.get_or_insert_with(|| {
                "service worker stopped; edit or restart the service map to retry".into()
            });
        }
        let targets = match active {
            Some(map) => map.session.targets.lock_checked("service targets")?.clone(),
            None => Default::default(),
        };
        let state = if !definition.enabled {
            ServiceState::Disabled
        } else if error.is_some() {
            ServiceState::Error
        } else if active.is_some() && targets.len() == definition.routes.len() {
            ServiceState::Ready
        } else if active.is_some() && !targets.is_empty() {
            ServiceState::Degraded
        } else {
            ServiceState::Waiting
        };
        Ok(ServiceMapStatus {
            state,
            routes: definition
                .routes
                .iter()
                .map(|route| {
                    let target = targets.get(&route.id);
                    ServiceRouteStatus {
                        route_id: route.id.clone(),
                        vm_id: references
                            .iter()
                            .find(|r| r.route_id == route.id)
                            .map(|r| r.vm_id.clone()),
                        run_id: target.and_then(|target| target.run_id.clone()),
                        generation: target.and(active).map(|map| map.session.generation),
                        state: if target.is_some() {
                            ServiceState::Ready
                        } else if definition.enabled {
                            ServiceState::Waiting
                        } else {
                            ServiceState::Disabled
                        },
                    }
                })
                .collect(),
            certificates: active
                .map(|map| map.certificates.clone())
                .unwrap_or_default(),
            error,
        })
    }
}
