use super::copy::{copy_private, snapshot_limits};
use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_wire::{IsolationMode, VmSpec};
use std::path::Path;
impl Runtime {
    pub(crate) async fn snapshot_paths(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<(String, String)> {
        let base = self.directory(&row.id).join("snapshots");
        tokio::fs::create_dir_all(&base).await?;
        anyhow::ensure!(
            !tokio::fs::symlink_metadata(&base)
                .await?
                .file_type()
                .is_symlink(),
            "managed snapshots directory cannot be a symlink"
        );
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let base = if spec.security.mode == IsolationMode::Jailed {
            firemage_runtime_host_checks::ensure_trusted_path(&base)?
        } else {
            tokio::fs::canonicalize(&base).await?
        };
        let state = resolve_path(&base, state)?;
        let memory = resolve_path(&base, memory)?;
        firemage_errors::ensure_valid!(
            state != memory,
            "snapshot state and memory paths must differ"
        );
        Ok((state, memory))
    }
    pub(crate) async fn snapshot_create(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<()> {
        let fc = firemage_firecracker::Firecracker::new(Path::new(&row.socket))?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let started = std::time::Instant::now();
        if spec.security.mode != IsolationMode::Jailed {
            fc.call("PUT", "/snapshot/create", serde_json::json!({"snapshot_type":"Full","snapshot_path":state,"mem_file_path":memory})).await?;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            tracing::info!(vm = %row.id, log_source = "snapshot", state, memory, elapsed_ms, "firecracker snapshot created");
            return Ok(());
        }
        let name = uuid::Uuid::new_v4().to_string();
        let guest_state = format!("/snapshots/{name}.state");
        let guest_memory = format!("/snapshots/{name}.memory");
        let sources = [&guest_state, &guest_memory]
            .map(|path| self.jail_root(row).join(path.trim_start_matches('/')));
        let (state_limit, memory_limit) = snapshot_limits(&spec);
        let mut copied = Vec::new();
        let result = async {
            fc.call("PUT", "/snapshot/create", serde_json::json!({"snapshot_type":"Full","snapshot_path":guest_state,"mem_file_path":guest_memory})).await?;
            for (source, destination, limit) in [
                (&sources[0], state, state_limit),
                (&sources[1], memory, memory_limit),
            ] {
                copy_private(source, Path::new(destination), limit).await?;
                copied.push(destination);
            }
            anyhow::Ok(())
        }
        .await;
        // Jail-side files never outlive the call; host copies only a successful one.
        for source in &sources {
            let _ = tokio::fs::remove_file(source).await;
        }
        match &result {
            Ok(()) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                tracing::info!(vm = %row.id, log_source = "snapshot", state, memory, elapsed_ms, "firecracker snapshot created");
            }
            Err(error) => {
                tracing::warn!(vm = %row.id, log_source = "snapshot", error = %format_args!("{error:#}"), "firecracker snapshot failed");
                for destination in copied {
                    let _ = tokio::fs::remove_file(destination).await;
                }
            }
        }
        result
    }
    pub(crate) async fn snapshot_import(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<(String, String)> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.security.mode != IsolationMode::Jailed {
            return Ok((state.into(), memory.into()));
        }
        let mut paths = Vec::new();
        let (state_limit, memory_limit) = snapshot_limits(&spec);
        for (source, name, limit) in [
            (state, "restore.state", state_limit),
            (memory, "restore.memory", memory_limit),
        ] {
            let destination = self.jail_root(row).join("snapshots").join(name);
            copy_private(Path::new(source), &destination, limit).await?;
            super::own(&destination, self.jail_uid(&row.id)?, 0o400)?;
            paths.push(format!("/snapshots/{name}"));
        }
        tracing::debug!(vm = %row.id, log_source = "snapshot", "snapshot files staged in the jail");
        Ok((paths.remove(0), paths.remove(0)))
    }
    pub(crate) async fn stage_jail_resources(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        disks: &crate::runs::RunDisks,
    ) -> anyhow::Result<()> {
        self.resource_path(row, "kernel", false).await?;
        self.resource_path_from(row, spec, &disks.root, "rootfs.ext4", true)
            .await?;
        if spec.initrd.is_some() {
            self.resource_path(row, "initrd", false).await?;
        }
        if self.directory(&row.id).join("seed.ext4").exists() {
            self.resource_path(row, "seed.ext4", false).await?;
        }
        for drive in &spec.drives {
            let name = crate::runs::drive_file(&drive.id);
            let source = disks
                .drives
                .get(&drive.id)
                .cloned()
                .unwrap_or_else(|| self.directory(&row.id).join(&name));
            self.resource_path_from(row, spec, &source, &name, !drive.read_only)
                .await?;
        }
        for volume in &spec.volumes {
            let name = volume.file_name();
            let source = self.directory(&row.id).join(&name);
            self.resource_path_from(row, spec, &source, &name, true)
                .await?;
        }
        Ok(())
    }
}

pub(super) fn resolve_path(base: &Path, value: &str) -> anyhow::Result<String> {
    let path = Path::new(value);
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .expected(firemage_errors::Kind::Invalid, "invalid snapshot filename")?;
    firemage_wire::ensure_name(
        name.strip_suffix(".json")
            .unwrap_or(name)
            .split('.')
            .next()
            .unwrap_or_default(),
    )?;
    firemage_errors::ensure_valid!(
        name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            && name != "."
            && name != "..",
        "invalid snapshot filename"
    );
    // The startup sweep owns `.tmp` names in this directory.
    firemage_errors::ensure_valid!(
        !name.ends_with(".tmp"),
        "snapshot filenames cannot end in .tmp"
    );
    if path.is_absolute() {
        firemage_errors::ensure_valid!(
            path.parent() == Some(base),
            "snapshots require a filename or this VM's managed snapshots directory"
        );
    } else {
        firemage_errors::ensure_valid!(
            path.components().count() == 1,
            "snapshot names cannot contain directories"
        );
    }
    let resolved = base.join(name);
    match std::fs::symlink_metadata(&resolved) {
        Ok(metadata) => firemage_errors::ensure_valid!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "snapshot path must be a regular file without symlinks"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(resolved
        .to_str()
        .expected(firemage_errors::Kind::Invalid, "non-UTF8 snapshot path")?
        .into())
}
