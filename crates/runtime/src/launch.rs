#![allow(unsafe_code)]
use crate::{Runtime, runs::RunDisks};
use anyhow::Context;
use firemage_firecracker::Firecracker;
use firemage_wire::{IsolationMode, VmSpec};
impl Runtime {
    pub(crate) async fn launch_snapshot(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let disks = self.persistent_disks(&row.id, &spec);
        self.launch_process(row, &spec, &disks, true).await
    }
    pub(crate) async fn launch_snapshot_with_assets(
        &self,
        row: &firemage_orm::vms::Model,
        prepared_spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let disks = self.persistent_disks(&row.id, prepared_spec);
        self.launch_process(row, prepared_spec, &disks, true).await
    }
    /// Spawns Firecracker (or the jailer) for `spec`, logging into `disks.logs`. Assets must
    /// already be materialized; a restore only checks that they exist.
    pub(crate) async fn launch_process(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        disks: &RunDisks,
        is_restore: bool,
    ) -> anyhow::Result<()> {
        let unit =
            firemage_trace_context::Unit::new(firemage_trace_context::Operation::FirecrackerSpawn);
        let launched = self.launch_vmm(row, spec, disks, is_restore);
        // The error can name the jail, socket and binary paths.
        unit.with_vm(&row.id)
            .run_reported(launched, |_| "firecracker did not start")
            .await
    }
    async fn launch_vmm(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        disks: &RunDisks,
        is_restore: bool,
    ) -> anyhow::Result<()> {
        self.ensure_isolation_policy(spec)?;
        if let Some(socket) = &spec.socket {
            crate::isolation::ensure_allowed_path(
                socket,
                self.config
                    .external_socket_roots
                    .as_deref()
                    .unwrap_or_default(),
                true,
            )?;
            tracing::info!(vm = %row.id, socket = %socket.display(), "attached to external firecracker socket");
            return Ok(());
        }
        if is_restore {
            self.ensure_prepared_assets(row, spec).await?;
            firemage_errors::ensure_state!(
                !self.is_rootfs_growth_required(&row.id, spec)?,
                "root disk growth is pending; start the VM normally before restoring a snapshot"
            );
        } else {
            self.ensure_rootfs_size(row, spec).await?;
        }
        let args = self.config.firecracker_args.as_deref().unwrap_or_default();
        firemage_errors::ensure_valid!(
            !args.iter().any(|arg| matches!(
                arg.as_str(),
                "--api-sock" | "--no-api" | "--log-path"
            ) || arg.starts_with("--api-sock=")
                || arg.starts_with("--log-path=")),
            "managed Firecracker requires its assigned API socket and log path"
        );
        let socket = std::path::Path::new(&row.socket);
        tokio::fs::create_dir_all(socket.parent().context("socket parent")?).await?;
        if socket.exists() {
            firemage_errors::ensure_state!(
                Firecracker::new(socket)?.state().await.is_err(),
                "VM socket already has a live Firecracker process"
            );
            tokio::fs::remove_file(socket).await?;
        }
        tokio::fs::create_dir_all(&disks.logs).await?;
        let logs = crate::logs::ProcessLogs::open(&disks.logs)?;
        let mut command = if spec.security.mode == IsolationMode::Jailed {
            firemage_errors::ensure_valid!(
                unsafe { libc::geteuid() } == 0,
                "jailed VMs require root host privileges"
            );
            self.jail_uid(&row.id)?;
            self.jailed_command(row, spec, &disks.logs).await?
        } else {
            let argv = self.firecracker_argv(row, &disks.logs);
            let mut command = tokio::process::Command::new(&argv[0]);
            command.args(&argv[1..]);
            command
        };
        if spec.security.mode != IsolationMode::Jailed {
            self.prepare_shell_directory(row, spec).await?;
        }
        let child = command
            .env_clear()
            .stdin(if spec.terminal {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .stdout(logs.serial)
            .stderr(logs.stderr)
            .spawn()?;
        let pid = child.id().map(|id| id as i32);
        self.children.lock().await.insert(row.id.clone(), child);
        let process_id = pid.context("missing Firecracker process id")?;
        let jailed = spec.security.mode == IsolationMode::Jailed;
        tracing::info!(vm = %row.id, pid = process_id, jailed, restore = is_restore, "firecracker started");
        firemage_queries::set_process(
            &self.db,
            &row.id,
            process_id,
            firemage_runtime_process::identity(process_id)?,
        )
        .await?;
        self.set_state(row.clone(), "starting", None, pid).await?;
        let fc = Firecracker::new(socket)?;
        let started = std::time::Instant::now();
        let deadline = started + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if fc.state().await.is_ok() {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                tracing::debug!(vm = %row.id, elapsed_ms, "firecracker api ready");
                if spec.security.mode == IsolationMode::Jailed {
                    self.secure_jail(row).await?;
                    self.prepare_shell_directory(row, spec).await?;
                    self.stage_jail_resources(row, spec, disks).await?;
                }
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // A VMM that died before its API answered puts its exit code on the spawn unit.
        if let Some(child) = self.children.lock().await.get_mut(&row.id)
            && let Ok(Some(status)) = child.try_wait()
            && let Some(code) = status.code()
        {
            firemage_trace_context::note_exit_code(code);
        }
        // Firecracker's or the jailer's last stderr line names the cause, such as a missing loader.
        let cause = crate::logs::last_line(&disks.logs.join("firecracker-stderr.log"))
            .map(|line| format!(": {line}"))
            .unwrap_or_default();
        Err(firemage_errors::upstream!(
            "Firecracker socket did not become ready{cause}; inspect Firecracker logs"
        ))
    }
}
