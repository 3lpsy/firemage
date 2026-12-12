use crate::Runtime;

impl Runtime {
    pub async fn owned_network_ids(&self) -> anyhow::Result<Vec<String>> {
        firemage_network::owned_network_ids(&self.network_routing()?).await
    }

    /// Retires exact unreferenced family rules and markers after the last owned guest is disposed.
    pub async fn cleanup_network_routing(&self) -> anyhow::Result<()> {
        firemage_network::cleanup_shared(&self.network_routing()?).await
    }

    /// Removes what a VM may have left on the host without needing its row or spec: egress
    /// listeners, the TAP and its nftables tables, and an empty cgroup. Returns what remains.
    pub async fn dispose_host_state(&self, id: &str) -> Vec<String> {
        let mut issues = Vec::new();
        let stopped = self.ensure_disposable_network_process(id).await;
        if let Err(error) = stopped {
            if let Ok(context) = self.network_routing() {
                let _ = firemage_network::suspend(&context, id).await;
            }
            self.services_vm_stopped(id).await;
            self.unregister_egress(id).await;
            issues.push(format!("VM {id} retains its network: {error:#}"));
            return issues;
        }
        self.services_vm_stopped(id).await;
        self.unregister_egress(id).await;
        if let Err(error) = self.netmon().teardown_network(id).await {
            issues.push(format!("VM {id} network cleanup: {error:#}"));
        }
        let cgroup = self.cgroup_path(id);
        if cgroup.exists() {
            let procs = std::fs::read_to_string(cgroup.join("cgroup.procs")).unwrap_or_default();
            if !procs.trim().is_empty() {
                issues.push(format!("cgroup {} still has processes", cgroup.display()));
            } else if let Err(error) = std::fs::remove_dir(&cgroup) {
                issues.push(format!("cgroup {}: {error}", cgroup.display()));
            }
        }
        issues
    }
    // Process checks happen before taking the namespace routing lock.
    async fn ensure_disposable_network_process(&self, id: &str) -> anyhow::Result<()> {
        if let Some(row) = firemage_queries::vms(&self.db, None)
            .await?
            .into_iter()
            .find(|row| row.id == id)
        {
            self.stop_process(&row).await?;
            return self.ensure_stopped_process(&row).await;
        }
        if !self
            .owned_network_ids()
            .await?
            .iter()
            .any(|owned| owned == id)
        {
            return Ok(());
        }
        if let Some((pid, start)) = self.owned_orphan_process(id).await? {
            firemage_runtime_process::stop(pid, start.clone()).await?;
            anyhow::ensure!(
                !firemage_runtime_process::is_alive(pid, &start),
                "owned orphan process is still live"
            );
            return Ok(());
        }
        anyhow::bail!(
            "owned TAP {id} has no verified process-exit evidence; retain its tag and data directory for recovery"
        )
    }

    pub(crate) async fn owned_orphan_process(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<(i32, String)>> {
        let (tap, _) = firemage_network::identifiers(id)?;
        let entries = match std::fs::read_dir(self.config.data_dir().join("sockets")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_none_or(|extension| extension != "sock") {
                continue;
            }
            let socket = path
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("invalid orphan socket path"))?;
            let Ok((pid, start)) = firemage_runtime_process::from_socket(socket).await else {
                continue;
            };
            let fc = firemage_firecracker::Firecracker::new(&path)?;
            let config = fc
                .call("GET", "/vm/config", serde_json::Value::Null)
                .await?;
            let Some(interfaces) = config["network-interfaces"].as_array() else {
                continue;
            };
            if interfaces.len() == 1
                && interfaces[0]["iface_id"] == "eth0"
                && interfaces[0]["host_dev_name"] == tap
            {
                firemage_wire::ensure_mac(
                    interfaces[0]["guest_mac"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("orphan NIC MAC is missing"))?,
                )?;
                return Ok(Some((pid, start)));
            }
        }
        Ok(None)
    }
    /// Stops Firecracker processes still answering on `sockets/*.sock` (jailed VMs symlink
    /// their jail socket there). Returns the socket paths that could not be handled.
    pub async fn stop_orphans(&self) -> Vec<String> {
        let mut issues = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.config.data_dir().join("sockets")) else {
            return issues;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "sock") {
                continue;
            }
            let Some(socket) = path.to_str() else {
                continue;
            };
            match firemage_runtime_process::from_socket(socket).await {
                Ok((pid, start)) => {
                    if let Err(error) = firemage_runtime_process::stop(pid, start).await {
                        issues.push(format!("{socket}: {error}"));
                    }
                }
                Err(error) => {
                    let io = error
                        .downcast_ref::<std::io::Error>()
                        .map(std::io::Error::kind);
                    if !matches!(
                        io,
                        Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
                    ) {
                        issues.push(format!("{socket}: {error}"));
                    }
                }
            }
        }
        issues
    }
}
