//! Host executables Firemage and the scenarios run, with the Fedora packages that provide them.

use anyhow::{Context, bail};
use std::{
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::Path,
    process::Command,
    time::Duration,
};

const TOOLS: &[(&str, &str)] = &[
    ("/usr/bin/bwrap", "bubblewrap"),
    ("/usr/bin/curl", "curl"),
    ("/usr/bin/git", "git-core"),
    ("/usr/bin/mount", "util-linux-core"),
    ("/usr/bin/setpriv", "util-linux"),
    ("/usr/bin/ssh", "openssh-clients"),
    ("/usr/bin/ssh-keygen", "openssh-clients"),
    ("/usr/bin/tar", "tar"),
    ("/usr/bin/unshare", "util-linux"),
    ("/usr/sbin/debugfs", "e2fsprogs"),
    ("/usr/sbin/e2fsck", "e2fsprogs"),
    ("/usr/sbin/ip", "iproute"),
    ("/usr/sbin/mkfs.ext4", "e2fsprogs"),
    ("/usr/sbin/modprobe", "kmod"),
    ("/usr/sbin/nft", "nftables"),
    ("/usr/sbin/resize2fs", "e2fsprogs"),
    ("/usr/sbin/sshd", "openssh-server"),
    ("/usr/sbin/sysctl", "procps-ng"),
];

/// Installs the packages of any missing tool; the guest is disposable, so dnf may change it.
pub fn ensure_tools() -> anyhow::Result<()> {
    let mut missing: Vec<&str> = TOOLS
        .iter()
        .filter(|(path, _)| !is_executable(Path::new(path)))
        .map(|(_, package)| *package)
        .collect();
    missing.sort_unstable();
    missing.dedup();
    if missing.is_empty() {
        return Ok(());
    }
    eprintln!("installing host packages: {}", missing.join(" "));
    let mut command = Command::new("dnf");
    command
        .args(["install", "-y", "--setopt=install_weak_deps=False"])
        .args(&missing);
    crate::process::checked(&mut command, Duration::from_secs(900))?;
    let absent: Vec<&str> = TOOLS
        .iter()
        .filter(|(path, _)| !is_executable(Path::new(path)))
        .map(|(path, _)| *path)
        .collect();
    if !absent.is_empty() {
        bail!("host tools still missing: {}", absent.join(" "));
    }
    Ok(())
}

/// Firecracker needs read-write `/dev/kvm`, which a guest has only with nested virtualization.
pub fn ensure_kvm() -> anyhow::Result<()> {
    let metadata = std::fs::metadata("/dev/kvm")
        .context("/dev/kvm is absent: the guest needs nested virtualization")?;
    if !metadata.file_type().is_char_device() {
        bail!("/dev/kvm is not a character device");
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .context("/dev/kvm is not readable and writable")?;
    Ok(())
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}
