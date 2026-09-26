use crate::{Runtime, view};
use anyhow::Context;
use firemage_firecracker::Firecracker;
use firemage_wire::{Vm, VmAction, VmSpec};
use serde_json::json;

impl Runtime {
    pub async fn action(&self, owner: &str, id: &str, action: VmAction) -> anyhow::Result<Vm> {
        let _guard = self.lock(id).await;
        let mut row = firemage_queries::vm(&self.db, owner, id).await?;
        if matches!(action, VmAction::Refresh) {
            return view(self.refresh(row).await?);
        }
        if matches!(
            action,
            VmAction::Launch | VmAction::Prepare | VmAction::Start { .. }
        ) {
            row = self.refresh(row).await?;
        }
        let fc = Firecracker::new(std::path::Path::new(&row.socket))?;
        let result = async {
            match action {
                VmAction::Launch | VmAction::Prepare | VmAction::Start { .. } => {
                    let is_start = matches!(action, VmAction::Start { .. });
                    let is_launch = matches!(action, VmAction::Launch);
                    let overrides = match action { VmAction::Start { overrides } => overrides, _ => None };
                    anyhow::ensure!(matches!(row.state.as_str(),"defined"|"stopped"|"failed") || (is_start && row.state == "ready"), "VM cannot launch from {}",row.state);
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    self.ensure_isolation_policy(&spec)?;
                    if spec.kind().is_job() {
                        anyhow::ensure!(is_start, "Job VMs run only through start");
                        self.start_job(&mut row, &fc, &spec, overrides).await?;
                        return Ok("running");
                    }
                    anyhow::ensure!(overrides.is_none(), "run overrides require a Job VM");
                    anyhow::ensure!(!is_launch || spec.security.mode != firemage_wire::IsolationMode::Jailed, "jailed VMs require prepare or start; manual launch requires trusted mode");
                    anyhow::ensure!(!is_launch || !self.is_restricted_network(owner, &spec).await?, "Firemage-only VMs require prepare or start");
                    let disks = self.persistent_disks(&row.id, &spec);
                    if row.state != "ready" {
                        row = self.set_state(row.clone(),"starting",None,None).await?;
                        if !is_launch { self.materialize_assets(&row, &spec).await?; }
                        self.launch_process(&row, &spec, &disks, false).await?;
                        if !is_launch { self.prepare(&row,&fc,&spec,&disks).await?; }
                    } else if spec.security.mode == firemage_wire::IsolationMode::Trusted && spec.socket.is_none() && self.is_preparation_required(&fc).await? {
                        row = self.set_state(row.clone(),"starting",None,row.pid).await?;
                        self.materialize_assets(&row, &spec).await?;
                        self.prepare(&row,&fc,&spec,&disks).await?;
                    }
                    if is_start { fc.call("PUT","/actions",json!({"action_type":"InstanceStart"})).await?; Ok("running") } else { Ok("ready") }
                },
                VmAction::Pause => { anyhow::ensure!(fc.state().await? == "Running", "VM must be running"); fc.call("PATCH","/vm",json!({"state":"Paused"})).await?; Ok("paused") },
                VmAction::Resume => { anyhow::ensure!(fc.state().await? == "Paused", "VM must be paused"); fc.call("PATCH","/vm",json!({"state":"Resumed"})).await?; Ok("running") },
                VmAction::Shutdown => { fc.call("PUT","/actions",json!({"action_type":"SendCtrlAltDel"})).await?; Ok("running") },
                VmAction::Stop => {
                    if row.state != "stopped" { self.stop_process(&row).await?; }
                    self.unregister_egress(id).await;
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    if spec.network.is_some() { let _ = self.teardown_network(id).await; }
                    self.cleanup_cgroup(&row).await?;
                    Ok("stopped")
                },
                VmAction::Snapshot { snapshot_path,memory_path } => {
                    ensure_persistent(&row)?;
                    anyhow::ensure!(fc.state().await? == "Paused", "pause VM before snapshotting");
                    let (snapshot_path, memory_path) = self.snapshot_paths(&row, &snapshot_path, &memory_path).await?;
                    ensure_absolute(&snapshot_path)?; ensure_absolute(&memory_path)?;
                    self.snapshot_create(&row, &snapshot_path, &memory_path).await?;
                    self.record_snapshot(&row, &snapshot_path, &memory_path).await?;
                    Ok("paused")
                },
                VmAction::Restore { snapshot_path,memory_path } => {
                    ensure_persistent(&row)?;
                    anyhow::ensure!(matches!(row.state.as_str(),"defined"|"stopped"), "restore requires a fresh VMM");
                    let (snapshot_path, memory_path) = self.snapshot_paths(&row, &snapshot_path, &memory_path).await?;
                    self.ensure_snapshot(&row, &snapshot_path, &memory_path).await?;
                    ensure_absolute(&snapshot_path)?; ensure_absolute(&memory_path)?;
                    row = self.set_state(row.clone(),"starting",None,None).await?;
                    self.launch_snapshot(&row).await?;
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    if let Some(net) = &spec.network {
                        self.network_tap(&row, net, &spec.monitoring).await?;
                    }
                    let (snapshot_path, memory_path) = self.snapshot_import(&row, &snapshot_path, &memory_path).await?;
                    let mut load = json!({"snapshot_path":snapshot_path,"mem_backend":{"backend_type":"File","backend_path":memory_path},"resume_vm":false});
                    if spec.web_terminal.is_some() { load["vsock_override"] = json!({"uds_path":self.shell_device_path(&row, &spec)}); }
                    fc.call("PUT", "/snapshot/load", load).await?; Ok("paused")
                },
                VmAction::Metadata { value } => { fc.call("PUT","/mmds",value).await?; Ok(row.state.as_str()) },
                VmAction::Refresh => unreachable!(),
            }
        }.await;
        match result {
            Ok(state) => {
                let state = state.to_owned();
                let pid = self
                    .children
                    .lock()
                    .await
                    .get(id)
                    .and_then(|c| c.id())
                    .map(|p| p as i32)
                    .or(row.pid)
                    .filter(|_| state != "stopped");
                view(self.set_state(row, &state, None, pid).await?)
            }
            Err(error) => {
                if row.state == "starting" {
                    let stopped = self.stop_process(&row).await.is_ok();
                    if stopped {
                        self.unregister_egress(id).await;
                        let _ = self.teardown_network(id).await;
                    }
                    self.set_state(
                        row,
                        if stopped { "failed" } else { "unknown" },
                        Some(error.to_string()),
                        None,
                    )
                    .await?;
                }
                Err(error)
            }
        }
    }
    pub(crate) async fn stop_process(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        let mut children = self.children.lock().await;
        if let Some(child) = children.get_mut(&row.id) {
            child.kill().await?;
            child.wait().await?;
            children.remove(&row.id);
        } else {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if row.pid.is_none() && spec.socket.is_none() {
                match tokio::net::UnixStream::connect(&row.socket).await {
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                        ) =>
                    {
                        match tokio::fs::remove_file(&row.socket).await {
                            Ok(()) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error.into()),
                        }
                        return Ok(());
                    }
                    Err(error) => return Err(error.into()),
                    Ok(_) => {
                        let (pid, start) = crate::process::from_socket(&row.socket).await?;
                        if spec.security.mode == firemage_wire::IsolationMode::Jailed {
                            self.ensure_jail_process(row, false).await?;
                        }
                        return crate::process::stop(pid, start).await;
                    }
                }
            }
            let pid = row
                .pid
                .context("attached VM process cannot be force-stopped; use shutdown")?;
            let start = row
                .process_start
                .clone()
                .context("missing process identity")?;
            if crate::process::is_alive(pid, &start) {
                crate::process::stop(pid, start).await?;
            }
        }
        Ok(())
    }
    /// One root-disk file of a stopped Persistent VM or of a Job run (`None` = latest run).
    pub async fn output(
        &self,
        owner: &str,
        id: &str,
        path: &str,
        run: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        let _guard = self.lock(id).await;
        let (spec, disk) = self
            .readable_disk(owner, id, run, "file extraction")
            .await?;
        let destination = self
            .directory(id)
            .join(format!("extract-{}", uuid::Uuid::new_v4()));
        let result = async {
            if spec.security.mode == firemage_wire::IsolationMode::Jailed {
                let _disk = crate::output_disk::claim_stopped_disk(&disk)?;
                firemage_assets::extract_jailed(&disk, path, &destination).await?;
            } else {
                firemage_assets::extract(&disk, path, &destination).await?;
            }
            anyhow::ensure!(
                tokio::fs::metadata(&destination).await?.len() <= 64 * 1024 * 1024,
                "output file exceeds 64 MiB"
            );
            Ok(tokio::fs::read(&destination).await?)
        }
        .await;
        let _ = tokio::fs::remove_file(destination).await;
        result
    }
}
fn ensure_persistent(row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
    let spec: VmSpec = serde_json::from_str(&row.spec)?;
    anyhow::ensure!(!spec.kind().is_job(), "snapshots require a Persistent VM");
    Ok(())
}
fn ensure_absolute(path: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        std::path::Path::new(path).is_absolute() && !path.contains('\0'),
        "snapshot paths must be absolute host paths"
    );
    Ok(())
}
