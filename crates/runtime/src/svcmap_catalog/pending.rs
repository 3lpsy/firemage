use crate::{Runtime, edit::CatalogUpdate};

impl Runtime {
    pub(super) async fn pending_unbound_service_update(
        &self,
        owner: &str,
        id: &str,
        revision: u64,
    ) -> anyhow::Result<Option<CatalogUpdate>> {
        let row = firemage_queries::service_map(&self.db, owner, id).await?;
        if u64::try_from(row.revision)? != revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let mut pending = self
            .catalog_updates()?
            .into_iter()
            .filter(|update| update.kind == "services" && update.resource == id);
        let update = pending.next();
        firemage_errors::ensure_state!(
            pending.next().is_none(),
            "conflicting service catalog updates"
        );
        if let Some(update) = &update {
            firemage_errors::ensure_state!(
                update.owner == owner
                    && (update.before == row.revision.to_string()
                        || update.after == row.revision.to_string()),
                "service catalog changed outside its incomplete update"
            );
            firemage_errors::ensure_state!(
                update.vms.is_empty()
                    && firemage_queries::service_map_references(&self.db, owner, id)
                        .await?
                        .is_empty(),
                "service has an incomplete update; Refresh an affected VM before changing it"
            );
        }
        Ok(update)
    }

    pub async fn delete_service_map(
        &self,
        owner: &str,
        id: &str,
        revision: u64,
    ) -> anyhow::Result<()> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        crate::spawn_operation(async move {
            runtime
                .delete_service_map_inner(&owner, &id, revision)
                .await
        })
        .await?
    }

    async fn delete_service_map_inner(
        &self,
        owner: &str,
        id: &str,
        revision: u64,
    ) -> anyhow::Result<()> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        let pending = self
            .pending_unbound_service_update(owner, id, revision)
            .await?;
        if !firemage_queries::service_map_references(&self.db, owner, id)
            .await?
            .is_empty()
        {
            return Err(firemage_queries::CatalogInUse.into());
        }
        // A recovering listener must finish before deletion drains its generation.
        let _configuration = self.lock(&format!("service-map:{id}")).await;
        self.stop_service_map(id).await;
        firemage_queries::delete_service_map(&self.db, owner, id, revision).await?;
        if let Some(pending) = pending {
            self.finish_catalog_update(&pending)?;
        }
        self.services.errors.lock().await.remove(id);
        Ok(())
    }
}
