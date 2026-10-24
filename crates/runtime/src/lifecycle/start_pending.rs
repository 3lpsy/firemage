use crate::Runtime;
use anyhow::Context;
use firemage_orm::vms;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartPending {
    version: u32,
    vm: String,
    process: Process,
    run: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Process {
    Managed { pid: i32, start: String },
    Attached { device: u64, inode: u64 },
}

impl Process {
    fn new(row: &vms::Model) -> anyhow::Result<Self> {
        if let Some(pid) = row.pid {
            return Ok(Self::Managed {
                pid,
                start: row.process_start.clone().context("missing VMM identity")?,
            });
        }
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
        anyhow::ensure!(spec.socket.is_some(), "missing managed VMM identity");
        let socket = std::fs::metadata(&row.socket)?;
        Ok(Self::Attached {
            device: socket.dev(),
            inode: socket.ino(),
        })
    }

    fn is_current(&self, row: &vms::Model) -> anyhow::Result<bool> {
        match self {
            Self::Managed { pid, start } => {
                Ok(row.pid == Some(*pid) && row.process_start.as_ref() == Some(start))
            }
            Self::Attached { device, inode } if row.pid.is_none() => {
                match std::fs::metadata(&row.socket) {
                    Ok(socket) => Ok(socket.dev() == *device && socket.ino() == *inode),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
                    Err(error) => Err(error.into()),
                }
            }
            Self::Attached { .. } => Ok(false),
        }
    }
}

fn read(path: &Path, id: &str) -> anyhow::Result<Option<StartPending>> {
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
        "start record is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 4096, "start record exceeds limit");
    let record: StartPending = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        record.version == 1 && record.vm == id,
        "invalid start record"
    );
    if let Process::Managed { pid, start } = &record.process {
        anyhow::ensure!(
            *pid > 1 && !start.is_empty() && start.len() <= 128,
            "invalid start process identity"
        );
    }
    if let Some(run) = &record.run {
        firemage_wire::ensure_asset_id(run)?;
    }
    Ok(Some(record))
}

impl Runtime {
    // The VM lock excludes another attempt while Running is visible to service resolution.
    pub(crate) async fn save_start_pending(
        &self,
        row: &vms::Model,
    ) -> anyhow::Result<StartPending> {
        let record = StartPending {
            version: 1,
            vm: row.id.clone(),
            process: Process::new(row)?,
            run: firemage_queries::active_run(&self.db, &row.owner_id, &row.id)
                .await?
                .map(|run| run.id),
        };
        crate::edit::durable_write(
            &self.directory(&row.id).join("start-pending.json"),
            &serde_json::to_vec(&record)?,
        )?;
        Ok(record)
    }

    pub(crate) async fn is_start_pending(&self, row: &vms::Model) -> anyhow::Result<bool> {
        let Some(record) = read(&self.directory(&row.id).join("start-pending.json"), &row.id)?
        else {
            return Ok(false);
        };
        if !record.process.is_current(row)? {
            return Ok(false);
        }
        let run = firemage_queries::active_run(&self.db, &row.owner_id, &row.id)
            .await?
            .map(|run| run.id);
        Ok(record.run == run)
    }

    pub(crate) fn clear_start_pending(&self, id: &str) -> anyhow::Result<()> {
        crate::edit::durable_remove(&self.directory(id).join("start-pending.json"))
    }

    // No await may follow successful retirement. Restore intent if unlink's directory sync fails.
    pub(super) fn complete_start_pending(&self, record: &StartPending) -> anyhow::Result<()> {
        if let Err(error) = self.clear_start_pending(&record.vm) {
            let restored = serde_json::to_vec(record)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| {
                    crate::edit::durable_write(
                        &self.directory(&record.vm).join("start-pending.json"),
                        &bytes,
                    )
                });
            if let Err(restore) = restored {
                tracing::warn!(vm = %record.vm, error = %restore, "failed to restore start cleanup intent");
            }
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/start_pending_tests.rs"]
mod tests;
