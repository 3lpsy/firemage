use super::journal::{durable_remove, durable_write};
use crate::Runtime;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogUpdate {
    pub version: u32,
    pub operation: String,
    pub kind: String,
    pub resource: String,
    pub owner: String,
    pub before: String,
    pub after: String,
    pub vms: Vec<CatalogVm>,
    pub error: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogVm {
    pub id: String,
    pub pid: Option<i32>,
    pub start: Option<String>,
}
impl Runtime {
    pub(crate) fn begin_catalog_update(
        &self,
        kind: &str,
        resource: &str,
        owner: &str,
        before: String,
        after: String,
        rows: &[firemage_orm::vms::Model],
    ) -> anyhow::Result<CatalogUpdate> {
        anyhow::ensure!(
            matches!(kind, "services" | "network" | "mount-ignore"),
            "invalid live catalog kind"
        );
        firemage_wire::ensure_asset_id(resource)?;
        firemage_wire::ensure_asset_id(owner)?;
        firemage_errors::ensure_state!(
            !self
                .catalog_updates()?
                .iter()
                .any(|update| update.kind == kind && update.resource == resource),
            "resource has an incomplete catalog update"
        );
        for row in rows {
            self.ensure_no_pending_update(&row.id)?;
            self.ensure_shutdown_not_pending(row)?;
        }
        let update = CatalogUpdate {
            version: 1,
            operation: uuid::Uuid::new_v4().to_string(),
            kind: kind.into(),
            resource: resource.into(),
            owner: owner.into(),
            before,
            after,
            vms: catalog_vms(rows),
            error: None,
        };
        self.save_catalog_update(&update)?;
        Ok(update)
    }
    // Reuse the durable operation file so both sides of the next database commit remain recoverable.
    pub(crate) fn advance_catalog_update(
        &self,
        previous: &CatalogUpdate,
        before: String,
        after: String,
        rows: &[firemage_orm::vms::Model],
    ) -> anyhow::Result<CatalogUpdate> {
        let update = CatalogUpdate {
            before,
            after,
            vms: catalog_vms(rows),
            error: None,
            ..previous.clone()
        };
        self.save_catalog_update(&update)?;
        Ok(update)
    }
    pub(crate) fn save_catalog_update(&self, update: &CatalogUpdate) -> anyhow::Result<()> {
        durable_write(
            &self
                .config
                .data_dir()
                .join("catalog-updates")
                .join(&update.operation),
            &serde_json::to_vec(update)?,
        )
    }
    pub(crate) fn finish_catalog_update(&self, update: &CatalogUpdate) -> anyhow::Result<()> {
        durable_remove(
            &self
                .config
                .data_dir()
                .join("catalog-updates")
                .join(&update.operation),
        )
    }
    pub(crate) fn catalog_updates(&self) -> anyhow::Result<Vec<CatalogUpdate>> {
        let entries = match std::fs::read_dir(self.config.data_dir().join("catalog-updates")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut updates = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(".update-") {
                continue;
            }
            anyhow::ensure!(
                entry.file_type()?.is_file() && entry.metadata()?.len() <= 1024 * 1024,
                "invalid catalog update file"
            );
            let update: CatalogUpdate = serde_json::from_slice(&std::fs::read(entry.path())?)?;
            anyhow::ensure!(
                update.version == 1
                    && update.vms.len() <= 4096
                    && matches!(
                        update.kind.as_str(),
                        "services" | "network" | "mount-ignore"
                    ),
                "invalid catalog update"
            );
            firemage_wire::ensure_asset_id(&update.operation)?;
            firemage_wire::ensure_asset_id(&update.resource)?;
            updates.push(update);
        }
        Ok(updates)
    }
    pub(crate) async fn recover_catalog_updates(&self) -> anyhow::Result<()> {
        for mut update in self.catalog_updates()? {
            let mut ids: Vec<_> = update.vms.iter().map(|vm| vm.id.clone()).collect();
            ids.sort();
            ids.dedup();
            let mut guards = Vec::new();
            for id in ids {
                guards.push(self.lock(&id).await);
            }
            // Another request may have completed this operation while we waited for VM locks.
            if !self
                .catalog_updates()?
                .iter()
                .any(|current| current.operation == update.operation)
            {
                continue;
            }
            let result = if update.kind == "services" {
                self.recover_service_update(&update).await
            } else if update.kind == "mount-ignore" {
                self.recover_mount_ignore_update(&update).await
            } else {
                self.recover_network_update(&update).await
            };
            match result {
                Ok(()) => self.finish_catalog_update(&update)?,
                Err(error) => {
                    update.error = Some(error.to_string());
                    self.save_catalog_update(&update)?;
                }
            }
        }
        Ok(())
    }
    pub(crate) async fn apply_service_catalog_update(
        &self,
        mut update: CatalogUpdate,
    ) -> anyhow::Result<()> {
        if let Err(error) = self
            .reconcile_service_map(&update.owner, &update.resource)
            .await
        {
            update.error = Some(error.to_string());
            self.save_catalog_update(&update)?;
            let recovery = if update.vms.is_empty() {
                "Reload the service map, then save to retry or disable it, or delete it."
            } else {
                "Refresh an affected VM to retry."
            };
            anyhow::bail!(
                "Service configuration saved; live update incomplete ({}): {error}. {recovery}",
                update.operation
            );
        }
        self.finish_catalog_update(&update)
    }
    pub(crate) async fn recover_service_update(
        &self,
        update: &CatalogUpdate,
    ) -> anyhow::Result<()> {
        let current =
            firemage_queries::service_map(&self.db, &update.owner, &update.resource).await;
        if current
            .as_ref()
            .is_err_and(|error| error.downcast_ref::<firemage_queries::NotFound>().is_some())
            && (update.before.is_empty() || update.vms.is_empty())
        {
            let _configuration = self.lock(&format!("service-map:{}", update.resource)).await;
            self.stop_service_map(&update.resource).await;
            self.services.errors.lock().await.remove(&update.resource);
            return Ok(());
        }
        let row = current?;
        let revision = row.revision.to_string();
        firemage_errors::ensure_state!(
            revision == update.before || revision == update.after,
            "service catalog changed outside its incomplete update"
        );
        self.services
            .enabled
            .store(true, std::sync::atomic::Ordering::Release);
        self.reconcile_service_map(&update.owner, &update.resource)
            .await
    }
}

fn catalog_vms(rows: &[firemage_orm::vms::Model]) -> Vec<CatalogVm> {
    rows.iter()
        .map(|row| CatalogVm {
            id: row.id.clone(),
            pid: row.pid,
            start: row.process_start.clone(),
        })
        .collect()
}
