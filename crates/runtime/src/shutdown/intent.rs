use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::{VmShutdownOperation, VmShutdownPhase};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShutdownRun {
    pid: Option<i32>,
    process_start: Option<String>,
    socket_device: u64,
    socket_inode: u64,
    #[serde(default)]
    pub(super) operation: Option<VmShutdownOperation>,
}

impl ShutdownRun {
    pub(super) fn new(row: &vms::Model) -> anyhow::Result<Self> {
        let socket = std::fs::metadata(&row.socket)?;
        Ok(Self {
            pid: row.pid,
            process_start: row.process_start.clone(),
            socket_device: socket.dev(),
            socket_inode: socket.ino(),
            operation: None,
        })
    }
    fn is_current(&self, row: &vms::Model) -> anyhow::Result<bool> {
        if self.pid != row.pid || self.process_start != row.process_start {
            return Ok(false);
        }
        match std::fs::metadata(&row.socket) {
            Ok(socket) => {
                Ok(self.socket_device == socket.dev() && self.socket_inode == socket.ino())
            }
            // A disappearing API socket does not prove the recorded process has exited.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error.into()),
        }
    }
    fn view(&self) -> VmShutdownOperation {
        self.operation
            .clone()
            .unwrap_or_else(|| VmShutdownOperation {
                id: format!("legacy-{}-{}", self.socket_device, self.socket_inode),
                requested_at_ms: None,
                phase: VmShutdownPhase::Accepted,
            })
    }
}

fn read(path: &Path) -> anyhow::Result<Option<ShutdownRun>> {
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "shutdown record is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 4096, "shutdown record exceeds limit");
    let record: ShutdownRun = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        record
            .process_start
            .as_ref()
            .is_none_or(|value| value.len() <= 128),
        "invalid shutdown process identity"
    );
    if let Some(operation) = &record.operation {
        anyhow::ensure!(
            uuid::Uuid::parse_str(&operation.id).is_ok(),
            "invalid shutdown operation identity"
        );
    }
    Ok(Some(record))
}

pub(super) fn replace_attempt(
    path: &Path,
    expected: &ShutdownRun,
    next: &ShutdownRun,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        read(path)?.as_ref() == Some(expected),
        "shutdown attempt changed before acknowledgment"
    );
    let mut confirmed = expected.clone();
    let operation = confirmed
        .operation
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("legacy shutdown is already accepted"))?;
    anyhow::ensure!(
        operation.phase == VmShutdownPhase::Unconfirmed,
        "shutdown is already accepted"
    );
    operation.phase = VmShutdownPhase::Accepted;
    anyhow::ensure!(
        next == &confirmed,
        "shutdown acknowledgment changed its request identity"
    );
    crate::edit::durable_write(path, &serde_json::to_vec(next)?)
}

pub(super) fn remove_attempt(path: &Path, expected: &ShutdownRun) -> anyhow::Result<()> {
    anyhow::ensure!(
        read(path)?.as_ref() == Some(expected),
        "shutdown attempt changed before rejection"
    );
    crate::edit::durable_remove(path)
}

impl Runtime {
    pub(crate) fn shutdown_operation(
        &self,
        row: &vms::Model,
    ) -> anyhow::Result<Option<VmShutdownOperation>> {
        if !matches!(row.state.as_str(), "running" | "paused" | "unknown") {
            return Ok(None);
        }
        match read(&self.directory(&row.id).join("shutdown-request.json"))? {
            Some(record) if record.is_current(row)? => Ok(Some(record.view())),
            _ => Ok(None),
        }
    }

    pub(crate) fn ensure_shutdown_not_pending(&self, row: &vms::Model) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.shutdown_operation(row)?.is_none(),
            "VM is shutting down; wait for it to exit or use Force Stop"
        );
        Ok(())
    }

    /// Call only after proving this recorded process stopped, while holding the VM lock.
    pub(crate) fn clear_shutdown(&self, row: &vms::Model) -> anyhow::Result<()> {
        let path = self.directory(&row.id).join("shutdown-request.json");
        if let Some(record) = read(&path)?
            && record.is_current(row)?
        {
            remove_attempt(&path, &record)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/shutdown_intent_tests.rs"]
mod tests;
