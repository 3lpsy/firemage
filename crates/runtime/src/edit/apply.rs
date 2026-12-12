use super::journal::Journal;
use crate::Runtime;
use firemage_wire::{Vm, VmSpec};

impl Runtime {
    // Save desired state before reconciling resources; keep the journal if the edit needs recovery.
    pub(super) async fn apply_live_edit(
        &self,
        row: firemage_orm::vms::Model,
        previous: &VmSpec,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<Vm> {
        self.save_update_journal(journal)?;
        tracing::debug!(vm = %row.id, journal = %journal.id, fields = ?journal.fields, "live config update journaled");
        let mut committed = false;
        let result = async {
            self.ensure_live_update_active(&row.id)?;
            if journal.fields.iter().any(|f| f == "mounts") {
                self.freeze_live_mounts(&row, previous, spec, journal)
                    .await?;
            }
            self.ensure_live_update_active(&row.id)?;
            // Recheck current grants immediately before the desired-state transaction.
            self.validate_dependencies(&row.owner_id, spec).await?;
            let saved = if journal.force_monitoring {
                firemage_queries::update_vm_spec_monitoring_live(
                    &self.db,
                    row.clone(),
                    spec.name.clone(),
                    serde_json::to_string(spec)?,
                )
                .await?
            } else {
                firemage_queries::update_vm_spec_live(
                    &self.db,
                    row.clone(),
                    spec.name.clone(),
                    serde_json::to_string(spec)?,
                )
                .await?
            };
            committed = true;
            tracing::debug!(vm = %row.id, journal = %journal.id, "live config committed; reconciling");
            self.reconcile_live_edit(&saved, spec, journal).await?;
            self.clear_update_journal(&row.id)?;
            crate::view(saved)
        }
        .await;
        self.end_live_mount_phase(&row.id);
        if let Err(error) = &result {
            journal.error = Some(format!("{error:#}"));
            if journal.frozen {
                // Drain transfers before thawing; a failed fence keeps the workload frozen for recovery.
                match self.fence_mount_transfers(&row.id, None).await {
                    Ok(()) => {
                        if self.abort_live_workload(&row, spec).await.is_ok() {
                            journal.frozen = false;
                        }
                    }
                    Err(fence) => {
                        journal.error =
                            Some(format!("{error:#}; transfer shutdown failed: {fence:#}"));
                    }
                }
            }
            tracing::warn!(vm = %row.id, journal = %journal.id, committed, frozen = journal.frozen, error = %format_args!("{error:#}"), "live config update incomplete");
            if !committed && !journal.frozen {
                self.clear_update_journal(&row.id)?;
            } else {
                self.save_update_journal(journal)?;
            }
            if committed {
                anyhow::bail!(
                    "Configuration saved; live update incomplete ({}): {error:#}. Refresh to retry or Stop the VM.",
                    journal.id
                );
            }
        }
        result
    }

    // Revoke old access, then validate and apply current bindings before thawing the workload.
    pub(super) async fn reconcile_live_edit(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<()> {
        self.revoke_live_resources(row, spec, journal).await?;
        self.ensure_live_update_active(&row.id)?;
        self.validate_dependencies(&row.owner_id, spec).await?;
        if journal.fields.iter().any(|f| f == "mounts") {
            self.apply_live_mounts(row, spec, journal).await?;
        }
        if journal.fields.iter().any(|f| f == "web_terminal") {
            if spec.web_terminal.is_none() {
                self.revoke_shell_connections(&row.id);
            }
            let terminal = spec
                .web_terminal
                .as_ref()
                .map(|terminal| terminal.config(true, firemage_wire::main_config(spec)));
            self.change_guest_control(
                row,
                spec,
                firemage_guest_control_protocol::Command::Terminal { config: terminal },
            )
            .await?;
        }
        if journal
            .fields
            .iter()
            .any(|f| f.starts_with("egress") || f == "socks_listener")
        {
            self.apply_live_egress(row, spec).await?;
        }
        if journal.fields.iter().any(|f| f == "security.cpu_percent") {
            self.apply_live_cpu(row, spec).await?;
        }
        if journal.fields.iter().any(|f| f == "monitoring") {
            self.netmon().apply_monitoring_live(row, spec).await?;
        }
        if journal.fields.iter().any(|f| f == "services") {
            self.services
                .enabled
                .store(true, std::sync::atomic::Ordering::Release);
            let mut ids: std::collections::BTreeSet<_> = spec
                .services
                .iter()
                .map(|s| s.service_map_id.clone())
                .collect();
            // Maps with removed bindings still need their old connections drained.
            ids.extend(
                journal
                    .previous_services
                    .iter()
                    .map(|binding| binding.service_map_id.clone()),
            );
            for id in ids {
                self.reconcile_service_map(&row.owner_id, &id).await?;
            }
        }
        if journal.frozen {
            self.clear_mounts_frozen(&row.id)?;
            self.thaw_live_workload(row, spec).await?;
            tracing::debug!(vm = %row.id, journal = %journal.id, "workload thawed after live update");
            journal.frozen = false;
            self.save_update_journal(journal)?;
        }
        Ok(())
    }
}
