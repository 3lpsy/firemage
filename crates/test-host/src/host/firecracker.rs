//! The pinned upstream Firecracker release, installed root-owned as the jailer requires.

use super::{Pinned, fetch_pinned};
use anyhow::Context;
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const VERSION: &str = "v1.17.0";
pub const FIRECRACKER: Pinned = Pinned {
    url: "https://github.com/firecracker-microvm/firecracker/releases/download/v1.17.0/firecracker-v1.17.0-x86_64.tgz",
    sha256: "06094a1108ae9e82aa4c23a775aa92758f53f1175d422270d9d6162cb9ade558",
};

/// The VMM and its jailer, statically linked, at root-owned paths named as Firemage expects.
#[derive(Debug, Clone)]
pub struct Vmm {
    pub firecracker: PathBuf,
    pub jailer: PathBuf,
}

impl Vmm {
    /// Downloads the release into `scratch` and installs both executables into `bin`.
    pub fn install(scratch: &Path, bin: &Path) -> anyhow::Result<Self> {
        let archive = scratch.join("firecracker.tgz");
        fetch_pinned(FIRECRACKER, &archive)?;
        let release = format!("release-{VERSION}-x86_64");
        let mut command = Command::new("tar");
        command
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(scratch)
            .args(["--no-same-owner", "--"])
            .arg(format!("{release}/firecracker-{VERSION}-x86_64"))
            .arg(format!("{release}/jailer-{VERSION}-x86_64"));
        crate::process::checked(&mut command, Duration::from_secs(120))?;
        std::fs::create_dir_all(bin)?;
        std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755))?;
        let vmm = Self {
            firecracker: bin.join("firecracker"),
            jailer: bin.join("jailer"),
        };
        for (name, destination) in [("firecracker", &vmm.firecracker), ("jailer", &vmm.jailer)] {
            let source = scratch
                .join(&release)
                .join(format!("{name}-{VERSION}-x86_64"));
            std::fs::copy(&source, destination)
                .with_context(|| format!("install {}", destination.display()))?;
            std::fs::set_permissions(destination, std::fs::Permissions::from_mode(0o755))?;
        }
        std::fs::remove_file(&archive)?;
        std::fs::remove_dir_all(scratch.join(&release))?;
        Ok(vmm)
    }
}
