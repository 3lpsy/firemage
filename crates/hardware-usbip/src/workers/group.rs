#![allow(unsafe_code)]
use anyhow::{Context, Result, ensure};
use firemage_cgroup as control;
use serde::{Deserialize, Serialize};
use std::{
    ffi::CString,
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbWorkerIdentity {
    pub boot: Uuid,
    pub lease: Uuid,
    pub parent: String,
    pub inode: u64,
    pub filesystem: u64,
}

impl UsbWorkerIdentity {
    pub fn ensure_valid(&self) -> Result<()> {
        ensure!(
            !self.boot.is_nil() && !self.lease.is_nil() && self.inode > 0,
            "invalid saved USB worker identity"
        );
        ensure_parent(&self.parent)
    }
}

pub struct UsbWorkerGroup {
    parent: File,
    directory: File,
    procs: Arc<File>,
    identity: UsbWorkerIdentity,
}

impl UsbWorkerGroup {
    /// Create an empty group before journaling; no device authority is acquired here.
    pub fn create(parent: &str, boot: Uuid, lease: Uuid) -> Result<Self> {
        ensure!(
            !boot.is_nil() && !lease.is_nil(),
            "invalid USB worker lease"
        );
        let parent_file = parent_directory(parent, true)?;
        let name = CString::new(format!("usb-{lease}"))?;
        ensure!(
            unsafe { libc::mkdirat(parent_file.as_raw_fd(), name.as_ptr(), 0o755) } == 0,
            "create exclusive USB worker group: {}",
            std::io::Error::last_os_error()
        );
        let result = (|| {
            let directory = control::open(&parent_file, &name, libc::O_RDONLY | libc::O_DIRECTORY)?;
            let metadata = directory.metadata()?;
            let procs = Arc::new(control::open(&directory, c"cgroup.procs", libc::O_WRONLY)?);
            Ok(Self {
                parent: parent_file.try_clone()?,
                directory,
                procs,
                identity: UsbWorkerIdentity {
                    boot,
                    lease,
                    parent: parent.into(),
                    inode: metadata.ino(),
                    filesystem: metadata.dev(),
                },
            })
        })();
        if result.is_err() {
            unsafe {
                libc::unlinkat(parent_file.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR);
            }
        }
        result
    }

    /// A missing group is already empty; a reused pathname must never become a kill target.
    pub fn recover(
        saved: UsbWorkerIdentity,
        expected_parent: &str,
        boot: Uuid,
    ) -> Result<Option<Self>> {
        saved.ensure_valid()?;
        ensure!(
            saved.boot == boot && saved.parent == expected_parent,
            "USB worker recovery scope changed"
        );
        let parent = match parent_directory(expected_parent, false) {
            Ok(parent) => parent,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let name = CString::new(format!("usb-{}", saved.lease))?;
        let directory = match control::open(&parent, &name, libc::O_RDONLY | libc::O_DIRECTORY) {
            Ok(file) => file,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = directory.metadata()?;
        ensure!(
            metadata.ino() == saved.inode && metadata.dev() == saved.filesystem,
            "USB worker cgroup identity changed"
        );
        let procs = Arc::new(control::open(&directory, c"cgroup.procs", libc::O_WRONLY)?);
        Ok(Some(Self {
            parent,
            directory,
            procs,
            identity: saved,
        }))
    }

    pub fn identity(&self) -> &UsbWorkerIdentity {
        &self.identity
    }
    pub fn procs(&self) -> Arc<File> {
        self.procs.clone()
    }

    pub fn revoke(&self) -> Result<()> {
        match control::write(&self.directory, c"cgroup.kill", b"1") {
            Err(error) if is_missing(&error) => Ok(()),
            result => result,
        }
    }

    pub fn is_empty(&self) -> Result<bool> {
        let value = match control::text(&self.directory, c"cgroup.events") {
            Ok(value) => value,
            Err(error) if is_missing(&error) => return Ok(true),
            Err(error) => return Err(error),
        };
        let populated = value
            .lines()
            .find_map(|line| line.strip_prefix("populated "));
        ensure!(
            matches!(populated, Some("0" | "1")),
            "invalid USB worker population status"
        );
        Ok(populated == Some("0"))
    }

    /// Wait for every descendant, including namespace wrappers, before restoring host drivers.
    pub fn ensure_stopped(&self, timeout: Duration) -> Result<()> {
        ensure!(
            !timeout.is_zero() && timeout <= Duration::from_secs(30),
            "invalid USB worker stop timeout"
        );
        self.revoke()?;
        let deadline = Instant::now() + timeout;
        while !self.is_empty()? {
            ensure!(
                Instant::now() < deadline,
                "USB workers are still releasing their device descriptors"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<()> {
        ensure!(self.is_empty()?, "USB worker cgroup remains populated");
        let name = CString::new(format!("usb-{}", self.identity.lease))?;
        let current = match control::open(&self.parent, &name, libc::O_RDONLY | libc::O_DIRECTORY) {
            Ok(current) => current,
            Err(error) if is_missing(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        let metadata = current.metadata()?;
        ensure!(
            metadata.ino() == self.identity.inode && metadata.dev() == self.identity.filesystem,
            "USB worker cgroup changed before removal"
        );
        ensure!(
            unsafe { libc::unlinkat(self.parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }
                == 0,
            "remove USB worker cgroup: {}",
            std::io::Error::last_os_error()
        );
        Ok(())
    }
}

impl Drop for UsbWorkerGroup {
    fn drop(&mut self) {
        let _ = self.revoke();
        if self.is_empty().unwrap_or(false) {
            let _ = self.remove();
        }
    }
}

pub(super) fn ensure_parent(parent: &str) -> Result<()> {
    control::ensure_relative(parent).context("invalid USB worker cgroup parent")
}

fn parent_directory(parent: &str, create: bool) -> Result<File> {
    ensure_parent(parent)?;
    control::open_path(parent, create)
}

fn is_missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}
