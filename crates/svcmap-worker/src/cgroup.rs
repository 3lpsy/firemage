use firemage_svcmap::ServiceWorkerLimits;
use std::{
    fs::{File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
pub(crate) struct Cgroup {
    pub procs: File,
    path: PathBuf,
}
impl Cgroup {
    /// Prepares the delegated parent (creating it and its controllers when allowed), then a
    /// fresh per-worker child with the configured limits.
    pub fn prepare(limits: &ServiceWorkerLimits) -> io::Result<Option<Self>> {
        limits.ensure_valid().map_err(io::Error::other)?;
        let Some(parent) = &limits.cgroup_parent else {
            if limits.require_cgroup {
                return Err(io::Error::other(
                    "service worker requires a delegated cgroup parent",
                ));
            }
            return Ok(None);
        };
        firemage_cgroup::ensure_parent(parent, &firemage_cgroup::SERVICE_CONTROLLERS)
            .map_err(|error| io::Error::other(format!("{error:#}")))?;
        let parent = std::fs::canonicalize(parent)?;
        if !parent.starts_with("/sys/fs/cgroup") || parent == std::path::Path::new("/sys/fs/cgroup")
        {
            return Err(io::Error::other("invalid service worker cgroup parent"));
        }
        remove_abandoned_groups(&parent);
        let pid = std::process::id();
        let start = process_start(pid)?;
        let path = parent.join(format!(
            "firemage-service-{pid}-{start}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&path)?;
        let result = (|| {
            std::fs::write(
                path.join("memory.max"),
                (u64::from(limits.memory_mib) * 1024 * 1024).to_string(),
            )?;
            std::fs::write(path.join("memory.swap.max"), "0")?;
            std::fs::write(path.join("pids.max"), limits.pids_max.to_string())?;
            std::fs::write(
                path.join("cpu.max"),
                format!("{} 100000", u64::from(limits.cpu_percent) * 1000),
            )?;
            let procs = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(path.join("cgroup.procs"))?;
            Ok(Self {
                procs,
                path: path.clone(),
            })
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir(path);
        }
        result.map(Some)
    }
}

fn process_start(pid: u32) -> io::Result<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    stat.rsplit_once(") ")
        .and_then(|(_, fields)| fields.split_whitespace().nth(19))
        .and_then(|start| start.parse().ok())
        .ok_or_else(|| io::Error::other("invalid service supervisor identity"))
}

// Only empty groups of dead supervisors are removed; a live owner's setup is untouched.
fn remove_abandoned_groups(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(suffix) = name
            .to_str()
            .and_then(|name| name.strip_prefix("firemage-service-"))
        else {
            continue;
        };
        let mut parts = suffix.splitn(3, '-');
        let (Some(pid), Some(start), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(pid), Ok(start), Ok(_)) = (
            pid.parse::<u32>(),
            start.parse::<u64>(),
            uuid::Uuid::parse_str(id),
        ) else {
            continue;
        };
        let is_abandoned = match process_start(pid) {
            Ok(current) => current != start,
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        if is_abandoned {
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "tests/cgroup_tests.rs"]
mod tests;
impl Drop for Cgroup {
    fn drop(&mut self) {
        let _ = std::fs::write(self.path.join("cgroup.kill"), "1");
        let _ = std::fs::remove_dir(&self.path);
    }
}
