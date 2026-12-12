use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_wire::{VmMaintenanceKind, VmMaintenanceOperation, VmMaintenancePhase};
use std::{
    collections::HashMap,
    os::unix::fs::OpenOptionsExt,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

pub(crate) type Operations = Arc<Mutex<HashMap<String, (String, CancellationToken)>>>;

pub(crate) struct Maintenance {
    runtime: Runtime,
    vm: String,
    pub operation: VmMaintenanceOperation,
    pub token: CancellationToken,
}

impl Drop for Maintenance {
    fn drop(&mut self) {
        self.runtime.maintenance.lock_for_cleanup().remove(&self.vm);
    }
}

impl Maintenance {
    pub fn ensure_active(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            !self.token.is_cancelled(),
            "VM maintenance was cancelled by Stop"
        );
        Ok(())
    }

    pub fn phase(&mut self, phase: VmMaintenancePhase) -> anyhow::Result<()> {
        self.ensure_active()?;
        self.operation.phase = phase;
        self.save()
    }

    pub fn finish<T>(&mut self, result: &anyhow::Result<T>) -> anyhow::Result<()> {
        self.operation.phase = if result.is_ok() {
            VmMaintenancePhase::Complete
        } else {
            VmMaintenancePhase::Failed
        };
        self.operation.error = result.as_ref().err().map(|error| {
            firemage_redact::scrub(&format!("{error:#}"))
                .chars()
                .take(4096)
                .collect()
        });
        self.save()
    }

    fn save(&self) -> anyhow::Result<()> {
        crate::edit::durable_write(
            &self.runtime.directory(&self.vm).join("maintenance.json"),
            &serde_json::to_vec(&self.operation)?,
        )
    }
}

impl Runtime {
    // Call under the VM lock, after ownership and lifecycle admission checks.
    pub(crate) fn begin_maintenance(
        &self,
        id: &str,
        kind: VmMaintenanceKind,
    ) -> anyhow::Result<Maintenance> {
        let mut active = self.maintenance.lock_checked("VM maintenance")?;
        firemage_errors::ensure_state!(
            !active.contains_key(id),
            "VM maintenance is already in progress"
        );
        let operation = VmMaintenanceOperation {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            phase: if kind == VmMaintenanceKind::Restart {
                VmMaintenancePhase::ShuttingDown
            } else {
                VmMaintenancePhase::Preparing
            },
            error: None,
        };
        let token = CancellationToken::new();
        let maintenance = Maintenance {
            runtime: self.clone(),
            vm: id.into(),
            operation,
            token,
        };
        // Publish the durable record before admitting any operation that could race its start.
        let saved = maintenance.save();
        if saved.is_ok() {
            active.insert(
                id.into(),
                (maintenance.operation.id.clone(), maintenance.token.clone()),
            );
        }
        drop(active);
        saved?;
        Ok(maintenance)
    }

    pub(crate) fn ensure_maintenance_available(
        &self,
        id: &str,
        own: Option<&str>,
    ) -> anyhow::Result<()> {
        let active = self.maintenance.lock_checked("VM maintenance")?;
        if let Some((operation, token)) = active.get(id) {
            firemage_errors::ensure_state!(
                own == Some(operation.as_str()),
                "VM maintenance is in progress; wait for it to finish"
            );
            firemage_errors::ensure_state!(
                !token.is_cancelled(),
                "VM maintenance was cancelled by Stop"
            );
        }
        Ok(())
    }

    pub(crate) fn cancel_maintenance(&self, id: &str) {
        if let Some((_, token)) = self.maintenance.lock_for_cleanup().get(id) {
            token.cancel();
        }
    }

    pub(crate) fn maintenance_operation(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<VmMaintenanceOperation>> {
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.directory(id).join("maintenance.json"))
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            file.metadata()?.is_file() && file.metadata()?.len() <= 64 * 1024,
            "invalid VM maintenance record"
        );
        let mut operation: VmMaintenanceOperation = serde_json::from_reader(file)?;
        let active = self.maintenance.lock_checked("VM maintenance")?;
        if operation.phase.is_active()
            && !active
                .get(id)
                .is_some_and(|(current, _)| *current == operation.id)
        {
            operation.phase = VmMaintenancePhase::Interrupted;
            operation.error = Some("Maintenance was interrupted before completion. Review the VM before retrying; an interrupted start is never replayed.".into());
        }
        Ok(Some(operation))
    }
}
