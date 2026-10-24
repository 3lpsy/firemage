use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Recovery always reconciles the current authorized database projection.
    pub(crate) async fn recover_live_update(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        let Some(mut journal) = self.update_journal(&row.id)? else {
            return Ok(());
        };
        if row.pid != Some(journal.pid)
            || row.process_start.as_deref() != Some(&journal.process_start)
            || !crate::process::is_alive(journal.pid, &journal.process_start)
        {
            self.clear_update_journal(&row.id)?;
            return Ok(());
        }
        anyhow::ensure!(
            matches!(row.state.as_str(), "running" | "paused" | "ready"),
            "live update requires a verified VM process"
        );
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let hash = firemage_wire::vm_spec_revision(&spec)?;
        let run = firemage_queries::active_run(&self.db, &row.owner_id, &row.id).await?;
        anyhow::ensure!(
            run.as_ref().map(|run| &run.id) == journal.run.as_ref(),
            "live update run identity changed"
        );
        let monitoring = run
            .as_ref()
            .and_then(|run| run.effective_monitoring.as_ref())
            .map(|json| serde_json::from_str::<firemage_wire::MonitoringSpec>(json))
            .transpose()?;
        let monitoring_committed = !journal.force_monitoring
            || journal.monitoring_before.is_none()
            || monitoring.as_ref() == Some(&journal.monitoring_after);

        let _admission = self.begin_live_update(&row.id)?;
        self.live_mounts.lock().expect("live mount updates").insert(
            row.id.clone(),
            spec.mounts
                .iter()
                .chain(&journal.previous_mounts)
                .map(|binding| binding.mount_id.clone())
                .collect(),
        );
        let result = async {
            anyhow::ensure!(
                hash == journal.before || hash == journal.after,
                "configuration changed outside the pending update; Stop the VM to reconcile it"
            );
            if journal.fields == ["mounts", "mount-retry"] {
                return self.reconcile_mount_retry(row, &spec, &mut journal).await;
            }
            // A pre-commit interruption only needs thawing; a saved edit must finish reconciling.
            if hash == journal.before && (hash != journal.after || !monitoring_committed) {
                if journal.frozen {
                    self.abort_live_workload(row, &spec).await?;
                }
            } else {
                self.reconcile_live_edit(row, &spec, &mut journal).await?;
            }
            self.clear_update_journal(&row.id)
        }
        .await;
        self.end_live_mount_phase(&row.id);
        if let Err(error) = &result {
            journal.error = Some(format!("{error:#}"));
            if journal.frozen {
                match self.fence_mount_transfers(&row.id, None).await {
                    Ok(()) => {
                        if self.abort_live_workload(row, &spec).await.is_ok() {
                            journal.frozen = false;
                        }
                    }
                    Err(fence) => {
                        journal.error =
                            Some(format!("{error:#}; transfer shutdown failed: {fence:#}"));
                    }
                }
            }
            self.save_update_journal(&journal)?;
        }
        self.live_updates
            .lock()
            .expect("live updates")
            .remove(&row.id);
        self.live_mounts
            .lock()
            .expect("live mount updates")
            .remove(&row.id);
        result
    }
    pub async fn recover_live_updates(&self) -> anyhow::Result<()> {
        self.recover_mount_revocations().await?;
        self.recover_catalog_updates().await?;
        for row in firemage_queries::vms(&self.db, None).await? {
            let _vm = self.lock(&row.id).await;
            if let Err(error) = self.recover_live_update(&row).await {
                tracing::warn!(vm = %row.id, %error, "live update remains incomplete");
            }
        }
        Ok(())
    }
}
