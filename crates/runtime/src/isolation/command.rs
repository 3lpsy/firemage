use crate::Runtime;
use firemage_wire::VmSpec;
use std::path::{Path, PathBuf};

/// Host-side settings the jailer needs beyond the VM definition.
pub(crate) struct JailSettings {
    pub jailer: PathBuf,
    pub firecracker: PathBuf,
    pub base: PathBuf,
    pub uid: String,
    pub parent_cgroup: String,
    pub file_limit: u64,
}
/// Jailer argv (program first) for a jailed VM; pure so plans and launches agree.
pub(crate) fn jailer_argv(id: &str, spec: &VmSpec, settings: &JailSettings) -> Vec<String> {
    let memory_max =
        (u64::from(spec.memory_mib) + u64::from(spec.security.memory_overhead_mib)) * 1024 * 1024;
    let cpu_max = super::cpu::cpu_quota(spec);
    [
        settings.jailer.to_string_lossy().into_owned(),
        "--id".into(),
        id.into(),
        "--exec-file".into(),
        settings.firecracker.to_string_lossy().into_owned(),
        "--uid".into(),
        settings.uid.clone(),
        "--gid".into(),
        settings.uid.clone(),
        "--chroot-base-dir".into(),
        settings.base.to_string_lossy().into_owned(),
        "--cgroup-version".into(),
        "2".into(),
        "--parent-cgroup".into(),
        settings.parent_cgroup.clone(),
        "--cgroup".into(),
        format!("memory.max={memory_max}"),
        "--cgroup".into(),
        "memory.swap.max=0".into(),
        "--cgroup".into(),
        format!("pids.max={}", spec.security.pids_max),
        "--cgroup".into(),
        format!("cpu.max={cpu_max} 100000"),
        "--resource-limit".into(),
        format!("no-file={}", spec.security.open_files),
        "--resource-limit".into(),
        format!("fsize={}", settings.file_limit),
        "--".into(),
        "--api-sock".into(),
        "/api.sock".into(),
        "--log-path".into(),
        "/firecracker.log".into(),
    ]
    .into()
}
/// Smallest fsize limit that still covers writable disks, a memory snapshot and the serial
/// log cap plus a rotation margin (the VMM's stdout counts against the same limit).
pub(crate) fn file_limit(
    spec: &VmSpec,
    disk_sizes: impl IntoIterator<Item = u64>,
    serial_max_bytes: u64,
) -> anyhow::Result<u64> {
    let margin = 64 * 1024 * 1024;
    let floor = ((u64::from(spec.memory_mib) * 1024 * 1024) + margin)
        .max(serial_max_bytes.saturating_add(margin));
    let minimum = disk_sizes.into_iter().fold(floor, u64::max);
    let limit = spec
        .security
        .file_size_mib
        .map(|v| v * 1024 * 1024)
        .unwrap_or(minimum);
    firemage_errors::ensure_valid!(
        limit >= minimum,
        "file_size_mib must cover writable disk sizes, guest memory plus 64 MiB for snapshots, and serial_max_bytes plus 64 MiB"
    );
    Ok(limit)
}
impl Runtime {
    /// Firecracker argv (program first) for a trusted host process logging into `logs`.
    pub(crate) fn firecracker_argv(
        &self,
        row: &firemage_orm::vms::Model,
        logs: &Path,
    ) -> Vec<String> {
        let mut argv = vec![
            self.config
                .firecracker
                .as_deref()
                .unwrap_or(Path::new("firecracker"))
                .to_string_lossy()
                .into_owned(),
        ];
        argv.extend(self.config.firecracker_args.iter().flatten().cloned());
        argv.extend(["--api-sock".into(), row.socket.clone(), "--log-path".into()]);
        argv.push(logs.join("firecracker.log").to_string_lossy().into_owned());
        argv
    }
    /// Jailer argv from configured paths and any already reserved identity; nothing is created.
    pub(crate) async fn resolved_jailer_argv(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<Vec<String>> {
        let mut sizes = Vec::new();
        for name in writable_disks(spec) {
            if let Ok(metadata) = tokio::fs::metadata(self.directory(&row.id).join(name)).await {
                sizes.push(metadata.len());
            }
        }
        let settings = JailSettings {
            jailer: self
                .config
                .jailer
                .clone()
                .unwrap_or_else(|| "jailer".into()),
            firecracker: self
                .config
                .firecracker
                .clone()
                .unwrap_or_else(|| "firecracker".into()),
            base: self.config.data_dir().join("jailer"),
            uid: self
                .jail_uid_reserved(&row.id)?
                .map_or_else(|| "<reserved on first start>".into(), |uid| uid.to_string()),
            parent_cgroup: self.parent_cgroup().into(),
            file_limit: file_limit(spec, sizes, self.config.serial_max_bytes())?,
        };
        Ok(jailer_argv(&row.id, spec, &settings))
    }
    pub(crate) fn parent_cgroup(&self) -> &str {
        self.config
            .jailer_cgroup_parent
            .as_deref()
            .unwrap_or("firemage")
    }
}
/// Root disk plus writable data drives and volumes, whose sizes bound the jail file limit.
pub(crate) fn writable_disks(spec: &VmSpec) -> impl Iterator<Item = String> + '_ {
    std::iter::once("rootfs.ext4".to_owned())
        .chain(
            spec.drives
                .iter()
                .filter(|d| !d.read_only)
                .map(|d| format!("drive-{}.img", d.id)),
        )
        .chain(spec.volumes.iter().map(firemage_wire::Volume::file_name))
}
