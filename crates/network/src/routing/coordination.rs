#![allow(unsafe_code)]
#[cfg(test)]
use super::coordination_open::open_at_root;
use super::coordination_open::{ensure_directory, is_root, namespace_name, open, open_at};
use anyhow::{Context, ensure};
use std::{
    ffi::CString,
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) struct NamespaceLock {
    pub(super) root: File,
    pub(super) root_path: PathBuf,
    pub(super) run: File,
    pub(super) directory: File,
    pub(super) namespace: File,
    pub(super) file: File,
    pub(super) name: CString,
    pub(super) path: PathBuf,
}

pub fn routing_lock_readiness() -> Result<String, String> {
    (|| -> anyhow::Result<String> {
        let path = PathBuf::from("/run/firemage-network").join(namespace_name()?.to_str()?);
        match open(false)? {
            Some(lock) => Ok(format!(
                "protected routing lock {} is accessible",
                lock.path.display()
            )),
            None => Ok(format!(
                "root can provision protected routing lock {}",
                path.display()
            )),
        }
    })()
    .map_err(|error| format!("{error:#}"))
}

impl NamespaceLock {
    pub async fn acquire() -> anyhow::Result<Self> {
        tokio::task::spawn_blocking(|| {
            let lock = open(true)?.context("routing lock was not provisioned")?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                lock.ensure_current()?;
                let result =
                    unsafe { libc::flock(lock.file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                if result == 0 {
                    lock.ensure_current()?;
                    return Ok(lock);
                }
                let error = std::io::Error::last_os_error();
                ensure!(
                    error.raw_os_error() == Some(libc::EWOULDBLOCK)
                        || error.raw_os_error() == Some(libc::EINTR),
                    "routing lock failed: {error}"
                );
                if Instant::now() >= deadline {
                    let error =
                        anyhow::anyhow!("timed out acquiring routing lock {}", lock.path.display());
                    return Err(error.context(crate::HostUnavailable::Lock));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
        .await?
    }
    pub fn ensure_current(&self) -> anyhow::Result<()> {
        let current_root = self.root_path.symlink_metadata()?;
        let pinned_root = self.root.metadata()?;
        ensure!(
            current_root.is_dir()
                && current_root.dev() == pinned_root.dev()
                && current_root.ino() == pinned_root.ino(),
            "routing coordination root inode was substituted"
        );
        ensure_directory(&self.root, false)?;
        ensure_directory(&self.run, false)?;
        let run = open_at(
            &self.root,
            &CString::new("run")?,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
        let directory = open_at(
            &self.run,
            &CString::new("firemage-network")?,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
        for (current, pinned) in [(&run, &self.run), (&directory, &self.directory)] {
            let (current, pinned) = (current.metadata()?, pinned.metadata()?);
            ensure!(
                current.dev() == pinned.dev() && current.ino() == pinned.ino(),
                "routing coordination ancestor inode was substituted"
            );
        }
        let (current, pinned) = (
            File::open("/proc/self/ns/net")?.metadata()?,
            self.namespace.metadata()?,
        );
        ensure!(
            current.dev() == pinned.dev() && current.ino() == pinned.ino(),
            "network namespace changed during managed mutation"
        );
        ensure_directory(&self.directory, true)?;
        let metadata = self.file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.uid() == 0
                && metadata.nlink() == 1
                && matches!(metadata.mode() & 0o7777, 0o600 | 0o660),
            "unsafe routing lock {}",
            self.path.display()
        );
        if !is_root() {
            ensure!(
                metadata.mode() & 0o7777 == 0o660 && is_operator(metadata.gid())?,
                "routing lock {} requires its trusted operator group and effective CAP_NET_ADMIN",
                self.path.display()
            );
        }
        let current = open_at(&self.directory, &self.name, libc::O_PATH)?;
        let current = current.metadata()?;
        ensure!(
            current.dev() == metadata.dev() && current.ino() == metadata.ino(),
            "routing lock inode was substituted at {}",
            self.path.display()
        );
        Ok(())
    }
}

fn is_operator(group: u32) -> anyhow::Result<bool> {
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    ensure!(count >= 0, "cannot inspect operator groups");
    let mut groups = vec![0; count as usize];
    ensure!(
        unsafe { libc::getgroups(count, groups.as_mut_ptr()) } >= 0,
        "cannot read operator groups"
    );
    let member = unsafe { libc::getegid() == group } || groups.contains(&group);
    let status = std::fs::read_to_string("/proc/self/status")?;
    let capabilities = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:\t"))
        .context("missing effective capabilities")?;
    Ok(member && u64::from_str_radix(capabilities.trim(), 16)? & (1 << 12) != 0)
}

#[cfg(test)]
mod tests;
