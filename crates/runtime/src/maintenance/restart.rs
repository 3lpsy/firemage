use crate::Runtime;
use firemage_wire::{Vm, VmAction, VmMaintenanceKind, VmMaintenancePhase, VmSpec};
use std::time::Duration;

impl Runtime {
    pub(crate) async fn restart_vm(&self, owner: &str, id: &str) -> anyhow::Result<Vm> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        self.spawn_operation(async move {
            let started = std::time::Instant::now();
            let (mut operation, revision) = {
                let _vm = runtime.lock(&id).await;
                let row = firemage_queries::vm(&runtime.db, &owner, &id).await?;
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                firemage_errors::ensure_state!(!spec.kind().is_job() && spec.is_managed_oci() && row.state == "running", "restart requires a running managed OCI Persistent VM");
                runtime.ensure_no_pending_update(&id)?;
                runtime.ensure_no_pending_restore(&id)?;
                (runtime.begin_maintenance(&id, VmMaintenanceKind::Restart)?, firemage_wire::vm_spec_revision(&spec)?)
            };
            let own = (operation.operation.id.clone(), revision);
            tracing::info!(operation = %own.0, "vm restart: shutting down guest");
            let result = async {
                let shutdown = Box::pin(runtime.action_inner(&owner, &id, VmAction::Shutdown, Some((&own.0, &own.1)))).await;
                if let Err(error) = shutdown {
                    let row = firemage_queries::vm(&runtime.db, &owner, &id).await?;
                    // Uncertain delivery is observed without sending a second shutdown request.
                    if runtime.shutdown_operation(&row)?.is_none() { return Err(error); }
                }
                let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
                loop {
                    operation.ensure_active()?;
                    let stopped = {
                        let _vm = runtime.lock(&id).await;
                        let row = firemage_queries::vm(&runtime.db, &owner, &id).await?;
                        let row = runtime.refresh(row).await?;
                        runtime.is_vm_stopped(&row).await && runtime.ensure_stopped_process(&row).await.is_ok()
                    };
                    if stopped { break; }
                    if tokio::time::Instant::now() >= deadline { return Err(firemage_errors::upstream!("Guest has not shut down after five minutes. No restart was attempted; use Refresh or Force Stop.")); }
                    tokio::select! {
                        _ = operation.token.cancelled() => operation.ensure_active()?,
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    }
                }
                operation.phase(VmMaintenancePhase::Starting)?;
                tracing::info!(operation = %own.0, "vm restart: guest stopped, starting");
                Box::pin(runtime.action_inner(&owner, &id, VmAction::start(), Some((&own.0, &own.1)))).await
            }.await;
            crate::outcome::log_outcome("vm restart", started, &result);
            operation.finish(&result)?;
            result?;
            runtime.view_current(firemage_queries::vm(&runtime.db, &owner, &id).await?)
        })?.await?
    }
}
