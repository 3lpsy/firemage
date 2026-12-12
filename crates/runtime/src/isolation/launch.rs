#![allow(unsafe_code)]
use crate::Runtime;
use firemage_wire::VmSpec;
use std::path::Path;
impl Runtime {
    /// Jailer command for `spec`; the jail's `/firecracker.log` is a hard link into `logs`.
    pub(crate) async fn jailed_command(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        logs: &Path,
    ) -> anyhow::Result<tokio::process::Command> {
        anyhow::ensure!(
            unsafe { libc::geteuid() } == 0,
            "jailed VMs require a root host provisioner with KVM, cgroup v2 and mount privileges"
        );
        let uid = self.jail_uid(&row.id)?;
        let jailer = firemage_runtime_host_checks::executable(
            self.config.jailer.as_deref().unwrap_or(Path::new("jailer")),
        )?;
        let firecracker = firemage_runtime_host_checks::executable(
            self.config
                .firecracker
                .as_deref()
                .unwrap_or(Path::new("firecracker")),
        )?;
        // The jailer copies Firecracker into a chroot with no dynamic loader.
        anyhow::ensure!(
            firecracker
                .file_name()
                .is_some_and(|name| name == "firecracker"),
            "jailed Firecracker executable must be named firecracker"
        );
        firemage_firecracker::ensure_static(&firecracker)?;
        let base = self.config.data_dir().join("jailer");
        tokio::fs::create_dir_all(&base).await?;
        let base = firemage_runtime_host_checks::ensure_trusted_path(&base)?;
        let root = self.jail_root(row);
        // A VMM still in the cgroup keeps its jail (and the socket inside it) so Stop can reach it.
        self.cleanup_cgroup(row).await?;
        anyhow::ensure!(
            Path::new("/sys/fs/cgroup/cgroup.controllers").is_file(),
            "jailed VMs require cgroup v2"
        );
        if root.exists() {
            tokio::fs::remove_dir_all(&root).await?;
        }
        tokio::fs::create_dir_all(&root).await?;
        super::own(&root, 0, 0o700)?;
        let log = root.join("firecracker.log");
        std::fs::hard_link(logs.join("firecracker.log"), &log)?;
        super::own(&log, uid, 0o600)?;
        let socket = Path::new(&row.socket);
        if tokio::fs::symlink_metadata(socket).await.is_ok() {
            tokio::fs::remove_file(socket).await?;
        }
        std::os::unix::fs::symlink(std::fs::canonicalize(&root)?.join("api.sock"), socket)?;
        let settings = super::JailSettings {
            jailer,
            firecracker,
            base,
            uid: uid.to_string(),
            parent_cgroup: self.parent_cgroup().into(),
            file_limit: self.jail_file_limit(row, spec).await?,
        };
        tracing::debug!(vm = %row.id, uid, root = %root.display(), cgroup = %settings.parent_cgroup, "jail prepared");
        let argv = super::jailer_argv(&row.id, spec, &settings);
        let mut command = tokio::process::Command::new(&argv[0]);
        command.args(&argv[1..]);
        Ok(command)
    }
    pub(crate) async fn secure_jail(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        let root = self.jail_root(row);
        super::own(&root, 0, 0o755)?;
        let resources = root.join("resources");
        tokio::fs::create_dir(&resources).await?;
        super::own(&resources, 0, 0o755)?;
        let snapshots = root.join("snapshots");
        tokio::fs::create_dir(&snapshots).await?;
        super::own(&snapshots, self.jail_uid(&row.id)?, 0o700)?;
        self.ensure_jail_process(row, false).await?;
        tracing::debug!(vm = %row.id, "jail secured");
        Ok(())
    }
    pub(crate) async fn ensure_jail_process(
        &self,
        row: &firemage_orm::vms::Model,
        is_started: bool,
    ) -> anyhow::Result<()> {
        let pid = firemage_runtime_process::socket_identity(&row.socket)
            .await?
            .0;
        anyhow::ensure!(
            firemage_runtime_process::is_same_file(
                Path::new(&format!("/proc/{pid}/root")),
                &self.jail_root(row)
            )?,
            "Firecracker is outside its assigned filesystem jail"
        );
        let membership = tokio::fs::read_to_string(format!("/proc/{pid}/cgroup")).await?;
        let expected = format!(
            "0::/{}/{}",
            self.config
                .jailer_cgroup_parent
                .as_deref()
                .unwrap_or("firemage"),
            row.id
        );
        anyhow::ensure!(
            membership.lines().any(|line| line == expected),
            "Firecracker did not enter its assigned cgroup"
        );
        let status = tokio::fs::read_to_string(format!("/proc/{pid}/status")).await?;
        let uid = self.jail_uid(&row.id)?;
        for field in ["Uid:", "Gid:"] {
            let values = status
                .lines()
                .find_map(|line| line.strip_prefix(field))
                .ok_or_else(|| anyhow::anyhow!("missing process identity"))?;
            anyhow::ensure!(
                values.split_whitespace().count() == 4
                    && values
                        .split_whitespace()
                        .all(|value| value.parse::<u32>().ok() == Some(uid)),
                "Firecracker did not drop to its assigned UID/GID"
            );
        }
        anyhow::ensure!(
            status
                .lines()
                .find_map(|line| line.strip_prefix("CapEff:"))
                .is_some_and(|value| value.trim() == "0000000000000000"),
            "Firecracker process retained effective capabilities"
        );
        // Firecracker installs the VMM/vCPU filters when building the guest, after the API filter.
        let mut tasks = tokio::fs::read_dir(format!("/proc/{pid}/task")).await?;
        let mut filtered = 0;
        while let Some(task) = tasks.next_entry().await? {
            let status = tokio::fs::read_to_string(task.path().join("status")).await?;
            let is_filtered =
                [("NoNewPrivs:", "1"), ("Seccomp:", "2")]
                    .iter()
                    .all(|(field, expected)| {
                        status
                            .lines()
                            .find_map(|line| line.strip_prefix(field))
                            .is_some_and(|value| value.trim() == *expected)
                    });
            anyhow::ensure!(
                !is_started || is_filtered,
                "running Firecracker thread lacks seccomp/no-new-privileges"
            );
            filtered += usize::from(is_filtered);
        }
        anyhow::ensure!(
            filtered > 0,
            "Firecracker API thread lacks seccomp/no-new-privileges"
        );
        Ok(())
    }
}
