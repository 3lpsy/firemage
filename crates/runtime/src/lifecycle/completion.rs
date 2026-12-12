use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::Vm;

impl Runtime {
    pub(super) async fn complete_action(
        &self,
        mut row: vms::Model,
        state: &str,
        is_start: bool,
        started_run_id: Option<String>,
    ) -> anyhow::Result<Vm> {
        let pending = if is_start {
            // Launch persists identity separately from the action's pre-spawn row.
            row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
            Some(self.save_start_pending(&row).await?)
        } else {
            None
        };
        let pid = self
            .children
            .lock()
            .await
            .get(&row.id)
            .and_then(|child| child.id())
            .map(|pid| pid as i32)
            .or(row.pid)
            .filter(|_| state != "stopped");
        let changed = state != row.state;
        let row = self.set_state(row, state, None, pid).await?;
        if changed {
            self.services_vm_started(&row).await?;
        }
        if is_start {
            tracing::info!(vm = %row.id, pid, state, run = started_run_id.as_deref(), "vm start completed");
        }
        let mut vm = self.view_current(row)?;
        vm.started_run_id = started_run_id;
        if let Some(pending) = pending {
            self.complete_start_pending(&pending)?;
        }
        Ok(vm)
    }
}
