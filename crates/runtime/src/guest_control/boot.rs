use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_wire::VmSpec;
use serde::{Deserialize, Serialize};
use std::io::Read;

pub(crate) const RECORD: &str = "guest-boot.json";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Boot {
    pub(super) version: u32,
    pub(super) pid: Option<i32>,
    pub(super) process_start: Option<String>,
    pub(super) vsock: bool,
    pub(super) control: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<firemage_guest_control_protocol::Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mount_run: Option<super::mount_run::MountRun>,
}

pub(crate) fn is_provisioned(spec: &VmSpec) -> bool {
    spec.is_provisioned()
}
impl Boot {
    pub(super) fn ensure_valid(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            matches!(self.version, 1 | 2)
                && (!self.control || self.vsock)
                && (self.version == 2) == self.mount_run.is_some(),
            "invalid guest boot contract"
        );
        if let Some(run) = &self.mount_run {
            anyhow::ensure!(self.control, "mount run requires managed guest control");
            anyhow::ensure!(
                self.status.is_some(),
                "mount run requires saved binding status"
            );
            run.ensure_valid()?;
        }
        anyhow::ensure!(
            self.process_start
                .as_ref()
                .is_none_or(|value| value.len() <= 128),
            "invalid guest boot process identity"
        );
        if let Some(status) = &self.status {
            firemage_guest_control_protocol::Config {
                generation: status.generation,
                mounts: status.mounts.clone(),
                terminal: None,
            }
            .ensure_valid()?;
            anyhow::ensure!(
                status.missing.len() <= 16
                    && status.missing.iter().all(|reason| reason.len() <= 1024),
                "guest boot capabilities exceed limit"
            );
        }
        Ok(())
    }
}
impl Runtime {
    pub(super) fn write_guest_boot(&self, id: &str, record: &Boot) -> anyhow::Result<()> {
        record.ensure_valid()?;
        firemage_config::write_private(
            &self.directory(id).join(RECORD),
            &serde_json::to_vec(record)?,
        )?;
        std::fs::File::open(self.directory(id))?.sync_all()?;
        Ok(())
    }
    pub(super) fn guest_boot(&self, id: &str) -> anyhow::Result<Boot> {
        read_boot_record(&self.directory(id).join(RECORD))
    }

    pub(crate) fn guest_boot_snapshot(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        match self.guest_boot(id) {
            Ok(record) => Ok(Some(serde_json::to_value(record)?)),
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub(crate) fn clear_guest_boot_snapshot(&self, id: &str) -> anyhow::Result<()> {
        match std::fs::remove_file(self.directory(id).join(RECORD)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
    pub(crate) fn restore_guest_boot_snapshot(
        &self,
        id: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let record: Boot = serde_json::from_value(value.clone())?;
        record.ensure_valid()?;
        self.write_guest_boot(id, &record)
    }
    pub(crate) fn is_managed_control_boot(&self, row: &firemage_orm::vms::Model) -> bool {
        self.guest_boot(&row.id).is_ok_and(|record| {
            record.control
                && record.pid.is_some()
                && record.pid == row.pid
                && record.process_start == row.process_start
        })
    }
    pub(crate) fn is_recorded_vsock(&self, id: &str, spec: &VmSpec) -> anyhow::Result<bool> {
        match self.guest_boot(id) {
            Ok(record) => Ok(record.vsock),
            Err(error) if is_missing(&error) => {
                Ok(spec.web_terminal.is_some() || !spec.mounts.is_empty())
            }
            Err(error) => Err(error),
        }
    }
    pub(crate) fn guest_mount_port(&self, row: &firemage_orm::vms::Model) -> u32 {
        if self.is_managed_control_boot(row) {
            firemage_guest_control_protocol::MOUNT_PORT
        } else {
            firemage_mount_protocol::PORT
        }
    }
    pub(crate) async fn record_guest_boot(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
        let record = Boot {
            version: 1,
            pid: row.pid,
            process_start: row.process_start,
            vsock: is_provisioned(spec),
            control: is_provisioned(spec),
            status: None,
            mount_run: None,
        };
        // Cold preparation retires the previous boot's suspension before publishing its identity.
        self.clear_mounts_frozen(&row.id)?;
        self.write_guest_boot(&row.id, &record)?;
        tracing::info!(vm = %row.id, log_source = "agent", pid = record.pid, vsock = record.vsock, control = record.control, "guest boot recorded");
        Ok(())
    }
    pub(crate) fn record_guest_control_status(
        &self,
        row: &firemage_orm::vms::Model,
        status: &firemage_guest_control_protocol::Status,
    ) -> anyhow::Result<()> {
        let mut record = self.guest_boot(&row.id)?;
        anyhow::ensure!(
            record.pid == row.pid && record.process_start == row.process_start,
            "guest boot process changed"
        );
        record.status = Some(status.clone());
        self.write_guest_boot(&row.id, &record)
    }
    pub(crate) async fn adopt_restored_guest_boot(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        let mut record = match self.guest_boot(&row.id) {
            Ok(record) => record,
            Err(error) if is_missing(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        let row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
        record.pid = row.pid;
        record.process_start = row.process_start;
        if let Some(run) = record.mount_run.as_mut() {
            firemage_errors::ensure_state!(
                run.phase == firemage_mount_types::MountRunPhase::Suspended,
                "mounted snapshot lacks owned suspension"
            );
            run.run_token = uuid::Uuid::new_v4().to_string();
            run.boot_bindings = record
                .status
                .as_ref()
                .expected(
                    firemage_errors::Kind::Conflict,
                    "mounted snapshot has no saved bindings",
                )?
                .mounts
                .iter()
                .map(firemage_guest_control_protocol::MountRunBinding::from)
                .collect();
        }
        self.write_guest_boot(&row.id, &record)?;
        tracing::info!(vm = %row.id, log_source = "agent", pid = record.pid, mount_run = record.mount_run.is_some(), "guest boot adopted after restore");
        Ok(())
    }
}

fn is_missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

pub(super) fn read_boot_record(path: &std::path::Path) -> anyhow::Result<Boot> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut bytes = Vec::new();
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "guest boot record is not a regular file"
    );
    file.take(266241).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 266240, "guest boot record exceeds limit");
    let record: Boot = serde_json::from_slice(&bytes)?;
    record.ensure_valid()?;
    Ok(record)
}
