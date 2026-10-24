use super::{cleanup::diagnostic, journal::Journal};
use crate::Runtime;
use anyhow::Result;

impl Runtime {
    pub(in crate::hardware) async fn recover_raw_usb(&self) -> Result<()> {
        self.hardware
            .raw
            .recovered
            .get_or_try_init(|| async {
                let _operations = self.hardware.raw.operations.lock().await;
                self.recover_raw_journals().await?;
                anyhow::Ok(())
            })
            .await?;
        Ok(())
    }

    pub(in crate::hardware) async fn retry_raw_recovery(&self) -> Result<()> {
        let _operations = self.hardware.raw.operations.lock().await;
        self.recover_raw_journals().await
    }

    async fn recover_raw_journals(&self) -> Result<()> {
        let rows = firemage_queries::usb_leases(&self.db).await?;
        let active_ids: Vec<_> = self
            .hardware
            .raw
            .active
            .lock()
            .await
            .values()
            .map(|active| active.row.id.clone())
            .collect();
        self.forget_restored_owners(&rows, &active_ids);
        if rows.is_empty() {
            return Ok(());
        }
        let boot = firemage_hardware_usbip::UsbHost::current_boot_id()?;
        for mut row in rows {
            if active_ids.contains(&row.id) {
                continue;
            }
            // Legacy kernel-USB/IP records cannot be safely reinterpreted as FD-backed leases.
            let mut journal = Journal::read(&row)?;
            let id = journal.workers.lease;
            let generation = u64::try_from(row.generation)?;
            self.remember_raw_recovery(&row).await;
            self.hardware.claims.raw(&journal.device.key, id)?;
            let result = async {
                update(&self.db, &mut row, &journal, "revoked", None).await?;
                // Reboot destroys all old processes and port claims; never inspect reused host paths.
                if journal.device.key.boot == boot {
                    let host = self.usb_host().await?;
                    let owner = self.raw_recovery_owner(host.clone(), &journal).await?;
                    owner.ensure_stopped().await?;
                    journal.device = owner.prepare_restore().await?;
                    update(&self.db, &mut row, &journal, "revoked", None).await?;
                    owner.restore().await?;
                }
                firemage_queries::delete_usb_lease(&self.db, id, generation).await?;
                self.hardware.claims.release_raw(&journal.device.key, id);
                self.forget_raw_owner(id);
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = result {
                update(
                    &self.db,
                    &mut row,
                    &journal,
                    "recovery-pending",
                    Some(&diagnostic(&error)),
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn remember_raw_recovery(&self, row: &firemage_orm::hardware_usb_leases::Model) {
        if let Ok(Some(binding)) =
            firemage_queries::vm_hardware(&self.db, &row.owner_id, &row.vm_id).await
            && let Ok(desired) =
                serde_json::from_str::<firemage_wire::HardwareGrants>(&binding.desired)
            && desired.grants.iter().any(|grant| {
                grant.id.to_string() == row.grant_id && grant.device.to_string() == row.device_id
            })
            && let Ok(grant) = row.grant_id.parse()
        {
            self.hardware
                .raw
                .seen
                .lock()
                .expect("raw USB history")
                .insert((row.vm_id.clone(), grant));
        }
    }
}

async fn update(
    db: &firemage_queries::DatabaseConnection,
    row: &mut firemage_orm::hardware_usb_leases::Model,
    journal: &Journal,
    stage: &str,
    error: Option<&str>,
) -> Result<()> {
    let record = serde_json::to_value(journal)?;
    firemage_queries::update_usb_lease(
        db,
        row.id.parse()?,
        u64::try_from(row.generation)?,
        &record,
        &row.stage,
        stage,
        error,
    )
    .await?;
    row.record = record.to_string();
    row.stage = stage.into();
    Ok(())
}
