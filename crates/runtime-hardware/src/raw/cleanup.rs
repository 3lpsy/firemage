use super::{journal::Journal, state::Active};
use crate::HardwareBroker;
use anyhow::Result;

impl HardwareBroker<'_> {
    pub(super) async fn persist_raw_lease(
        &self,
        active: &mut Active,
        stage: &str,
        error: Option<&str>,
    ) -> Result<()> {
        let workers = Journal::read(&active.row)?.workers;
        let device = active
            .owner
            .prepared
            .lock()
            .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
            .saved()
            .clone();
        let record = serde_json::to_value(Journal::new(device, workers))?;
        firemage_queries::update_usb_lease(
            self.host.db(),
            active.row.id.parse()?,
            active.generation,
            &record,
            &active.row.stage,
            stage,
            error,
        )
        .await?;
        active.row.record = record.to_string();
        active.row.stage = stage.into();
        Ok(())
    }

    /// A raw USB device taken back from its VM, as one `hardware.detach` unit.
    pub(super) async fn cleanup_raw_usb(&self, active: Active) -> Result<()> {
        let unit =
            firemage_trace_context::Unit::new(firemage_trace_context::Operation::HardwareDetach)
                .with_vm(&active.vm.id);
        unit.run_result(self.cleanup_raw_usb_once(active)).await
    }

    // Fence both processes first; only an empty exact cgroup permits host restoration.
    async fn cleanup_raw_usb_once(&self, mut active: Active) -> Result<()> {
        active.revoke();
        let result = async {
            self.persist_raw_lease(&mut active, "revoked", None).await?;
            active.owner.ensure_stopped().await?;
            if let Some(worker) = active.worker.take() {
                worker.shutdown().await;
                let status = worker.status();
                if let Some(reason) = &status.reason {
                    tracing::warn!(vm = %active.vm.id, device = %active.grant.device, %reason,
                        "raw USB worker stopped with an error");
                }
                self.sample_raw_usb(&mut active, &status).await;
            }
            if let Some(adapter) = active.adapter.take() {
                adapter.shutdown().await?;
            }
            active.owner.prepare_restore().await?;
            self.persist_raw_lease(&mut active, "revoked", None).await?;
            active.owner.restore().await?;
            let id = active.row.id.parse()?;
            firemage_queries::delete_usb_lease(self.host.db(), id, active.generation).await?;
            self.hardware.claims.release_raw(&active.key, id);
            self.forget_raw_owner(id)?;
            anyhow::Ok(())
        }
        .await;
        self.raw_closed(&mut active).await;
        if let Err(error) = &result {
            self.raw_event(
                &active,
                firemage_wire::HardwareOperation::RecoveryFailure,
                firemage_wire::HardwareVerdict::Failed,
                0,
                0,
                Default::default(),
            )
            .await;
            let _ = self
                .persist_raw_lease(&mut active, "recovery-pending", Some(&diagnostic(error)))
                .await;
        }
        if let Ok(spec) = serde_json::from_str(&active.vm.spec) {
            let _ = self
                .detach_raw_guest(&active.vm, &spec, active.row.id.parse()?, active.generation)
                .await;
        }
        result
    }
}

pub(super) fn diagnostic(error: &anyhow::Error) -> String {
    error
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .scan(0, |size, c| {
            *size += c.len_utf8();
            (*size <= 512).then_some(c)
        })
        .collect()
}
