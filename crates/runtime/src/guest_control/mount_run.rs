use super::boot::Boot;
use crate::Runtime;
use anyhow::Context;
use firemage_guest_control_protocol::{Binding, MOUNT_CONTROL_VERSION, MountRunBinding, Status};
use firemage_mount_types::MountRunPhase;
use firemage_orm::vms;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MountRun {
    pub(super) run_token: String,
    pub(super) phase: MountRunPhase,
    pub(super) control_version: u32,
    pub(super) boot_bindings: Vec<MountRunBinding>,
    pub(super) freeze_owner: Option<String>,
}
impl MountRun {
    pub(super) fn ensure_valid(&self) -> anyhow::Result<()> {
        firemage_guest_control_protocol::ensure_mount_run_token(&self.run_token)?;
        firemage_guest_control_protocol::ensure_mount_run_bindings(&self.boot_bindings)?;
        anyhow::ensure!(
            self.control_version == MOUNT_CONTROL_VERSION
                && self.phase != MountRunPhase::Unavailable
                && (self.phase == MountRunPhase::Suspended) == self.freeze_owner.is_some(),
            "invalid saved mount run contract"
        );
        if let Some(owner) = &self.freeze_owner {
            firemage_guest_control_protocol::ensure_mount_run_token(owner)?;
        }
        Ok(())
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct MountRunIdentity {
    pub(crate) run_token: String,
    pub(crate) phase: MountRunPhase,
    pub(crate) control_version: u32,
    pub(crate) boot_bindings: Vec<MountRunBinding>,
    pub(crate) current_bindings: Vec<Binding>,
    pub(crate) pid: i32,
    pub(crate) process_start: String,
}

fn identity(record: &Boot, row: &vms::Model) -> anyhow::Result<Option<MountRunIdentity>> {
    let Some(run) = &record.mount_run else {
        return Ok(None);
    };
    let Some((pid, process_start)) = row.pid.zip(row.process_start.as_deref()) else {
        return Ok(None);
    };
    if record.pid != Some(pid)
        || record.process_start.as_deref() != Some(process_start)
        || !firemage_runtime_process::is_alive(pid, process_start)
    {
        return Ok(None);
    }
    Ok(Some(MountRunIdentity {
        run_token: run.run_token.clone(),
        phase: run.phase,
        control_version: run.control_version,
        boot_bindings: run.boot_bindings.clone(),
        current_bindings: record
            .status
            .as_ref()
            .context("mount run has no recorded binding status")?
            .mounts
            .clone(),
        pid,
        process_start: process_start.into(),
    }))
}

impl Runtime {
    /// Saved identity is read without VM/worker guards and checked against the actual VMM.
    pub(crate) fn guest_mount_run_identity(
        &self,
        row: &vms::Model,
    ) -> anyhow::Result<Option<MountRunIdentity>> {
        match self.guest_boot(&row.id) {
            Ok(record) => identity(&record, row),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Capture boot choices once after the current helper proved the v2 capability contract.
    pub(crate) fn prepare_guest_mount_run(
        &self,
        row: &vms::Model,
        status: &Status,
    ) -> anyhow::Result<MountRunIdentity> {
        let mut record = self.guest_boot(&row.id)?;
        anyhow::ensure!(
            record.control && record.pid == row.pid && record.process_start == row.process_start,
            "guest boot process changed"
        );
        if record.mount_run.is_none() {
            tracing::info!(vm = %row.id, log_source = "agent", bindings = status.mounts.len(), "guest mount run started");
            record.version = 2;
            record.mount_run = Some(MountRun {
                run_token: uuid::Uuid::new_v4().to_string(),
                phase: MountRunPhase::Preparing,
                control_version: MOUNT_CONTROL_VERSION,
                boot_bindings: status.mounts.iter().map(MountRunBinding::from).collect(),
                freeze_owner: None,
            });
        }
        record.status = Some(status.clone());
        self.write_guest_boot(&row.id, &record)?;
        identity(&record, row)?.context("current guest process identity is unavailable")
    }

    pub(crate) fn record_guest_mount_phase(
        &self,
        row: &vms::Model,
        phase: MountRunPhase,
        owner: Option<String>,
    ) -> anyhow::Result<()> {
        let mut record = self.guest_boot(&row.id)?;
        anyhow::ensure!(
            record.pid == row.pid && record.process_start == row.process_start,
            "guest boot process changed"
        );
        let run = record
            .mount_run
            .as_mut()
            .context("guest has no compatible mount run")?;
        tracing::debug!(vm = %row.id, log_source = "agent", from = ?run.phase, to = ?phase, "guest mount run phase");
        run.phase = phase;
        run.freeze_owner = owner;
        self.write_guest_boot(&row.id, &record)
    }

    pub(crate) fn guest_mount_freeze_owner(
        &self,
        row: &vms::Model,
    ) -> anyhow::Result<Option<String>> {
        let record = self.guest_boot(&row.id)?;
        anyhow::ensure!(
            record.pid == row.pid && record.process_start == row.process_start,
            "guest boot process changed"
        );
        Ok(record.mount_run.and_then(|run| run.freeze_owner))
    }
}
