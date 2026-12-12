use super::probes::{is_root, is_writable, nearest_existing};
use crate::{Check, Scope};
use firemage_config::Server;
use std::path::{Path, PathBuf};

/// Host facts the jailer rules read; gathered only for jailed scopes.
#[derive(Clone, Debug)]
pub struct JailFacts {
    pub is_root: bool,
    pub jailer: Result<PathBuf, String>,
    /// `Err` names every overlapping entry, or that the range is unset.
    pub range: Result<(), String>,
    pub data_dir: DataDir,
    pub cgroup2: Cgroup2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataDir {
    Trusted,
    Untrusted(String),
    /// `serve` creates it; holds the trust result of its nearest existing ancestor.
    Missing(Result<(), String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cgroup2 {
    Unmounted,
    /// The jailer's parent cgroup, or the root while that is missing.
    Mounted {
        target: PathBuf,
        is_writable: bool,
    },
}

impl JailFacts {
    pub fn gather(config: &Server) -> Self {
        let jailer = config.jailer.clone().unwrap_or_else(|| "jailer".into());
        let range = match (config.jailer_uid_base, config.jailer_uid_count) {
            (Some(base), Some(count)) => {
                match firemage_runtime_host_checks::reserved_range_overlaps(base, count) {
                    Ok(overlaps) if overlaps.is_empty() => Ok(()),
                    Ok(overlaps) => Err(format!(
                        "jailer identity range overlaps {}",
                        overlaps.join("; ")
                    )),
                    Err(error) => Err(error.to_string()),
                }
            }
            _ => Err("jailer_uid_base and jailer_uid_count are required".into()),
        };
        Self {
            is_root: is_root(),
            jailer: firemage_runtime_host_checks::executable(&jailer)
                .map_err(|error| format!("{}: {error}", jailer.display())),
            range,
            // The jail base lives under the data directory, whose whole ancestry must be trusted.
            data_dir: directory_trust(&config.data_dir()),
            cgroup2: cgroup2(config),
        }
    }
}

/// Trust of a directory and its ancestors, or of its nearest existing ancestor while missing.
pub(crate) fn directory_trust(path: &Path) -> DataDir {
    let error = match firemage_runtime_host_checks::ensure_trusted_path(path) {
        Ok(_) => return DataDir::Trusted,
        Err(error) => error,
    };
    let is_missing = error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    if !is_missing {
        return DataDir::Untrusted(error.to_string());
    }
    DataDir::Missing(match nearest_existing(path) {
        Some(ancestor) => firemage_runtime_host_checks::ensure_trusted_path(&ancestor)
            .map(drop)
            .map_err(|error| error.to_string()),
        None => Err(format!("{}: {error}", path.display())),
    })
}

fn cgroup2(config: &Server) -> Cgroup2 {
    if !Path::new("/sys/fs/cgroup/cgroup.controllers").is_file() {
        return Cgroup2::Unmounted;
    }
    let parent = Path::new("/sys/fs/cgroup")
        .join(config.jailer_cgroup_parent.as_deref().unwrap_or("firemage"));
    let target = if parent.is_dir() {
        parent
    } else {
        "/sys/fs/cgroup".into()
    };
    Cgroup2::Mounted {
        is_writable: is_writable(&target),
        target,
    }
}

/// root, jailer, jailer-range, jailer-fsize, data-dir and cgroup2 rows; skips when not jailed.
pub fn rules(facts: Option<&JailFacts>, config: &Server, scope: &Scope) -> Vec<Check> {
    let Some(facts) = facts.filter(|_| scope.jailed) else {
        return [
            "root",
            "jailer",
            "jailer-range",
            "jailer-fsize",
            "data-dir",
            "cgroup2",
        ]
        .map(|id| Check::skip(id, "only jailed VMs need it"))
        .into();
    };
    let root = if facts.is_root {
        Check::ok("root", "running as root")
    } else {
        Check::fail("root", "jailed VMs require root").with_fix("run Firemage as root")
    };
    let jailer = match &facts.jailer {
        Ok(path) => Check::ok("jailer", path.display().to_string()),
        Err(error) => Check::fail("jailer", error).with_fix(super::vmm::TRUSTED_INSTALL),
    };
    let range = match &facts.range {
        Ok(()) => Check::ok("jailer-range", "no host account or subordinate id overlaps the range"),
        Err(error) => Check::fail("jailer-range", error).with_fix(
            "set jailer_uid_base and jailer_uid_count to a range no account, group or subordinate id uses",
        ),
    };
    vec![
        root,
        jailer,
        range,
        file_size(config, scope.jail_file_size_mib),
        data_dir_row(facts, config),
        cgroup2_row(&facts.cgroup2),
    ]
}

// The VMM's console output counts against its fsize rlimit: a limit without room above
// the serial cap would end the VMM on SIGXFSZ, so the launch refuses it.
fn file_size(config: &Server, mib: Option<u64>) -> Check {
    let Some(mib) = mib else {
        return Check::skip("jailer-fsize", "depends on each VM's file_size_mib");
    };
    let serial_cap = config.serial_max_bytes();
    if mib.saturating_mul(1024 * 1024) < serial_cap.saturating_add(64 * 1024 * 1024) {
        Check::warn(
            "jailer-fsize",
            format!(
                "file_size_mib = {mib} leaves no room above serial_max_bytes = {serial_cap} plus 64 MiB; the launch refuses it"
            ),
        )
        .with_fix("raise file_size_mib or lower serial_max_bytes")
    } else {
        Check::ok(
            "jailer-fsize",
            format!("file_size_mib = {mib} leaves room above the serial cap"),
        )
    }
}

fn data_dir_row(facts: &JailFacts, config: &Server) -> Check {
    const FIX: &str =
        "make the data directory and every ancestor root-owned and not group/world writable";
    let path = config.data_dir();
    let mut warnings = Vec::new();
    match &facts.data_dir {
        DataDir::Untrusted(error) | DataDir::Missing(Err(error)) => {
            return Check::fail("data-dir", error).with_fix(FIX);
        }
        DataDir::Missing(Ok(())) => {
            warnings.push(format!("{} is missing; serve creates it", path.display()))
        }
        DataDir::Trusted => {}
    }
    if path.is_relative() {
        warnings.push(format!(
            "{} is relative to the working directory",
            path.display()
        ));
    }
    if warnings.is_empty() {
        Check::ok(
            "data-dir",
            format!(
                "{} and its ancestors are root-owned and protected",
                path.display()
            ),
        )
    } else {
        Check::warn("data-dir", warnings.join("; "))
            .with_fix("set an absolute data_dir that exists")
    }
}

fn cgroup2_row(cgroup2: &Cgroup2) -> Check {
    match cgroup2 {
        Cgroup2::Unmounted => Check::fail("cgroup2", "cgroup v2 is not mounted at /sys/fs/cgroup")
            .with_fix("boot with the unified cgroup v2 hierarchy"),
        Cgroup2::Mounted {
            target,
            is_writable: false,
        } => Check::fail("cgroup2", format!("{} is not writable", target.display()))
            .with_fix("run Firemage as root"),
        Cgroup2::Mounted {
            target,
            is_writable: true,
        } => Check::ok("cgroup2", format!("{} is writable", target.display())),
    }
}
