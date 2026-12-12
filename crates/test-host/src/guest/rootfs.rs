//! The shared guest root filesystem: pinned Alpine minirootfs plus the init contract, the
//! candidate guest helper and any extra files, packed as ext4 without mounting it on the host.

use crate::host::{Pinned, fetch_pinned};
use anyhow::Context;
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

/// Firecracker's CI guest kernel: virtio block, net and vsock, cgroup v2 and IPv6 built in.
pub const KERNEL: Pinned = Pinned {
    url: "https://s3.amazonaws.com/spec.ccfc.min/firecracker-ci/v1.15/x86_64/vmlinux-6.1.155",
    sha256: "e20e46d0c36c55c0d1014eb20576171b3f3d922260d9f792017aeff53af3d4f2",
};
pub const ALPINE: Pinned = Pinned {
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/alpine-minirootfs-3.22.7-x86_64.tar.gz",
    sha256: "57e364a241bab0699cd8a760c0fd7b270e9cbcbd3cee822cb2b07ca6d925c16c",
};
/// The `/init` implementing the bring-your-own-init contract (`mount_init = "managed-v1"`).
pub const INIT: &str = include_str!("init.sh");
const SIZE_MIB: u64 = 256;

/// A host file copied into the guest image, root-owned, at an absolute guest path.
#[derive(Debug, Clone)]
pub struct GuestFile {
    pub source: PathBuf,
    pub destination: &'static str,
    pub mode: u32,
}

/// Builds `destination` and keeps the fetched Alpine tarball at `archive_destination`; `scratch`
/// holds the extracted tree only while this runs.
pub fn build_rootfs(
    scratch: &Path,
    destination: &Path,
    archive_destination: &Path,
    files: &[GuestFile],
) -> anyhow::Result<()> {
    fetch_pinned(ALPINE, archive_destination)?;
    let tree = scratch.join("rootfs");
    std::fs::create_dir(&tree)?;
    // Extracted as root so every entry keeps the archive's root ownership and modes.
    let mut command = Command::new("tar");
    command
        .arg("-xzf")
        .arg(archive_destination)
        .arg("-C")
        .arg(&tree)
        .args(["--numeric-owner", "--same-owner", "--same-permissions"]);
    crate::process::checked(&mut command, Duration::from_secs(120))?;
    write_file(&tree.join("init"), INIT.as_bytes(), 0o755)?;
    for file in files {
        let relative = file
            .destination
            .strip_prefix('/')
            .filter(|path| !path.split('/').any(|part| part.is_empty() || part == ".."))
            .with_context(|| format!("unsafe guest path {}", file.destination))?;
        let bytes = std::fs::read(&file.source)
            .with_context(|| format!("read {}", file.source.display()))?;
        write_file(&tree.join(relative), &bytes, file.mode)?;
    }
    std::fs::File::create(destination)?.set_len(SIZE_MIB * 1024 * 1024)?;
    let mut command = Command::new("mkfs.ext4");
    command
        .args(["-q", "-F", "-L", "rootfs", "-d"])
        .arg(&tree)
        .arg(destination);
    crate::process::checked(&mut command, Duration::from_secs(300))?;
    std::fs::remove_dir_all(&tree)?;
    Ok(())
}

fn write_file(path: &Path, bytes: &[u8], mode: u32) -> anyhow::Result<()> {
    let parent = path.parent().context("guest file directory")?;
    std::fs::create_dir_all(parent)?;
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}
