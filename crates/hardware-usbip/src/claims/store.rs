#![allow(unsafe_code)]
use crate::UsbHost;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    fs::{DirBuilder, File, Metadata, OpenOptions},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

pub(super) struct Store {
    root: File,
    path: PathBuf,
    is_fixture: bool,
    is_creator: bool,
}

impl Store {
    pub fn production() -> Result<Self> {
        Self::open(Path::new("/run/firemage-usbip"), false)
    }

    pub fn host(host: &UsbHost) -> Result<Self> {
        if host.is_fixture {
            Self::open(&host.sysfs.join("locks"), true)
        } else {
            Self::production()
        }
    }

    fn open(path: &Path, is_fixture: bool) -> Result<Self> {
        Self::open_mode(
            path,
            is_fixture,
            is_fixture || unsafe { libc::geteuid() } == 0,
        )
    }

    pub(super) fn open_mode(path: &Path, is_fixture: bool, is_creator: bool) -> Result<Self> {
        if is_creator {
            match DirBuilder::new().mode(0o755).create(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error).context("create host USB claim directory"),
            }
        }
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .context(
                "host USB claims need root-owned /run/firemage-usbip setup; see docs/HARDWARE.md",
            )?;
        let store = Self {
            root,
            path: path.into(),
            is_fixture,
            is_creator,
        };
        store.ensure_current()?;
        if is_creator {
            store
                .root
                .set_permissions(std::fs::Permissions::from_mode(0o755))?;
            for name in ["admission", "unknown-services", "raw-leases"] {
                store.open_file(name)?;
            }
        }
        Ok(store)
    }

    fn ensure_current(&self) -> Result<()> {
        let metadata = self.root.metadata()?;
        ensure!(
            metadata.is_dir()
                && metadata.mode() & 0o022 == 0
                && (self.is_fixture || metadata.uid() == 0),
            "USB claim directory must be root-owned and not writable by other users"
        );
        ensure_same(&metadata, &std::fs::symlink_metadata(&self.path)?)
    }

    pub fn lock(&self, name: &str, operation: i32) -> Result<File> {
        ensure!(
            matches!(name, "admission" | "unknown-services" | "raw-leases")
                || crate::model::is_bus_id(name),
            "invalid USB claim name"
        );
        self.ensure_current()?;
        let file = self.open_file(name)?;
        ensure!(
            unsafe { libc::flock(file.as_raw_fd(), operation | libc::LOCK_NB) } == 0,
            "USB device or uncorrelated host service is held by another Firemage process"
        );
        self.ensure_current()?;
        ensure_same(
            &file.metadata()?,
            &std::fs::symlink_metadata(self.path.join(name))?,
        )?;
        Ok(file)
    }

    fn open_file(&self, name: &str) -> Result<File> {
        let is_sentinel = matches!(name, "admission" | "unknown-services" | "raw-leases");
        ensure!(
            self.is_creator || is_sentinel,
            "non-root USB service claims require shared sentinels"
        );
        let flags = if self.is_creator {
            libc::O_RDWR | libc::O_CREAT
        } else {
            libc::O_RDONLY
        };
        let mode = if is_sentinel { 0o644 } else { 0o600 };
        let name_c = CString::new(name)?;
        // Pin lookup to the verified directory, with creation mode supplied explicitly.
        let fd = unsafe {
            libc::openat(
                self.root.as_raw_fd(),
                name_c.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                mode,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error())
                .context("open root-provisioned host USB claim; see docs/HARDWARE.md");
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.nlink() == 1
                && metadata.mode() & if is_sentinel { 0o022 } else { 0o077 } == 0
                && (self.is_fixture || metadata.uid() == 0),
            "invalid host USB claim file"
        );
        if self.is_creator && is_sentinel {
            file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        }
        self.ensure_current()?;
        ensure_same(
            &file.metadata()?,
            &std::fs::symlink_metadata(self.path.join(name))?,
        )?;
        Ok(file)
    }
}

fn ensure_same(pinned: &Metadata, current: &Metadata) -> Result<()> {
    ensure!(
        pinned.dev() == current.dev()
            && pinned.ino() == current.ino()
            && pinned.file_type() == current.file_type(),
        "host USB claim path changed"
    );
    Ok(())
}
