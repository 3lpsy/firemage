pub(super) use super::history::merge;
use crate::Runtime;
use firemage_mount_types::MountDiagnostics;
use std::{
    io::{self, Read, Write},
    path::Path,
};

pub(super) fn read(path: &Path, mount: &str) -> anyhow::Result<MountDiagnostics> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(MountDiagnostics {
                mount_id: mount.into(),
                ..Default::default()
            });
        }
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= 64 * 1024,
        "mount diagnostics exceed size limit"
    );
    let value: MountDiagnostics = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        value.mount_id == mount && value.retained.len() <= 32,
        "invalid mount diagnostics"
    );
    value.current.ensure_valid().map_err(anyhow::Error::msg)?;
    for issue in &value.retained {
        issue.issue.ensure_valid().map_err(anyhow::Error::msg)?;
    }
    Ok(value)
}

impl Runtime {
    /// The supervisor supplies authenticated worker status; this store outlives worker restarts.
    pub(crate) async fn record_mount_diagnostics(
        &self,
        mount: &str,
        status: &firemage_mount_worker::WorkerStatus,
    ) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(mount)?;
        let root = self.config.data_dir().join("mount-diagnostics").join(mount);
        let mount = mount.to_owned();
        let snapshots = status.diagnostics.clone();
        let guard = self.lock(&format!("mount-diagnostics:{mount}")).await;
        let attached: std::collections::BTreeSet<_> =
            firemage_queries::mount_references(&self.db, &mount)
                .await?
                .into_iter()
                .map(|row| row.vm_id)
                .collect();
        let registration_mount = mount.clone();
        let watches = crate::spawn_blocking_operation(move || {
            let _guard = guard;
            let mut watches = Vec::new();
            std::fs::create_dir_all(&root)?;
            for entry in std::fs::read_dir(&root)? {
                let entry = entry?;
                let name = entry.file_name();
                if let Some(vm) = name.to_str().and_then(|name| name.strip_suffix(".json"))
                    && firemage_wire::ensure_asset_id(vm).is_ok()
                    && !attached.contains(vm)
                {
                    std::fs::remove_file(entry.path())?;
                }
            }
            for (vm, mut snapshot) in snapshots {
                firemage_wire::ensure_asset_id(&vm)?;
                if !attached.contains(&vm) { continue; }
                snapshot.ensure_valid().map_err(anyhow::Error::msg)?;
                let path = root.join(format!("{vm}.json"));
                let mut value = read(&path, &mount)?;
                if snapshot.observed_at_ms <= value.current.observed_at_ms {
                    if let Some(watch) = super::watch::pending(&value, Some(&snapshot)) { watches.push((vm, watch)); }
                    continue;
                }
                if snapshot.activity.is_none() { snapshot.activity = value.current.activity.clone(); }
                if !snapshot.scan_complete && snapshot.error.is_none() { snapshot.error = value.current.error.clone(); }
                let unchanged = super::history::is_unchanged(&snapshot, &value.current);
                if value.current.observed_at_ms != 0 && unchanged && snapshot.observed_at_ms.saturating_sub(value.current.observed_at_ms) < 30_000 {
                    if let Some(watch) = super::watch::pending(&value, Some(&snapshot)) { watches.push((vm, watch)); }
                    continue;
                }
                if snapshot.error != value.current.error {
                    if let Some(error) = &snapshot.error {
                        tracing::warn!(mount=%mount, vm=%vm, error=%error, activity=?snapshot.activity, "mount attachment synchronization failed");
                    } else if snapshot.scan_complete && value.current.error.is_some() {
                        tracing::info!(mount=%mount, vm=%vm, "mount attachment synchronization recovered");
                    }
                }
                for issue in &snapshot.issues {
                    if !value.retained.iter().any(|previous| previous.issue.is_same_issue(issue) && previous.resolved_at_ms.is_none()) {
                        tracing::warn!(mount=%mount, vm=%vm, side=?issue.side, code=?issue.code,
                            path=%issue.path, reason=%issue.message, "mount file deferred");
                    }
                }
                if let Some(activity) = &snapshot.activity {
                    tracing::info!(mount=%mount, vm=%vm, phase=?activity.phase,
                        entries=activity.entries_scanned, bytes_hashed=activity.bytes_hashed,
                        bytes_staged=activity.bytes_staged, bytes_transferred=activity.bytes_transferred,
                        metrics=?activity.metrics,
                        operations=activity.operations_completed, total=?activity.operations_total,
                        elapsed_ms=activity.elapsed_ms, budget_remaining_ms=activity.budget_remaining_ms,
                        outcome=if snapshot.scan_complete { "committed" } else { "in-progress" },
                        "mount synchronization progress");
                }
                merge(&mut value, &snapshot);
                let bytes = serde_json::to_vec(&value)?;
                anyhow::ensure!(bytes.len() <= 64 * 1024, "mount diagnostics exceed size limit");
                let mut temporary = tempfile::NamedTempFile::new_in(&root)?;
                temporary.write_all(&bytes)?;
                temporary.as_file().sync_all()?;
                temporary.persist(&path).map_err(|error| error.error)?;
                std::fs::File::open(&root)?.sync_all()?;
                if let Some(watch) = super::watch::pending(&value, Some(&snapshot)) { watches.push((vm, watch)); }
            }
            anyhow::Ok(watches)
        }).await??;
        self.register_mount_issue_watches(&registration_mount, watches)
            .await;
        Ok(())
    }
}
