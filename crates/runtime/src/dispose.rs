use crate::Runtime;

impl Runtime {
    /// Removes what a VM may have left on the host without needing its row or spec: egress
    /// listeners, the TAP and its nftables tables, and an empty cgroup. Returns what remains.
    pub async fn dispose_host_state(&self, id: &str) -> Vec<String> {
        let mut issues = Vec::new();
        self.unregister_egress(id).await;
        // `remove` is not idempotent (a missing TAP fails), so its errors carry no signal.
        let _ = self.teardown_network(id).await;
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
            match crate::process::from_socket(socket).await {
                Ok((pid, start)) => {
                    if let Err(error) = crate::process::stop(pid, start).await {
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
