#![allow(unsafe_code)]
use anyhow::Context;
use std::{
    ffi::{CString, OsStr, OsString},
    fs::File,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
};

pub(super) struct Target {
    pub path: PathBuf,
    pub directory: File,
    name: OsString,
    identity: (u64, u64),
    pub mode: u32,
}
impl Target {
    pub fn current() -> anyhow::Result<Self> {
        let path = std::env::current_exe()?;
        anyhow::ensure!(
            path.is_absolute(),
            "installed executable path is not absolute"
        );
        let parent = path.parent().context("executable directory missing")?;
        anyhow::ensure!(
            !["/usr/bin", "/usr/sbin", "/bin", "/sbin"]
                .iter()
                .any(|root| path.starts_with(root)),
            "package-managed binaries require a manual update"
        );
        for ancestor in parent.ancestors() {
            let metadata = std::fs::symlink_metadata(ancestor)?;
            anyhow::ensure!(
                metadata.is_dir()
                    && metadata.mode() & 0o022 == 0
                    && (metadata.uid() == 0 || metadata.uid() == unsafe { libc::geteuid() }),
                "executable directory must be owned by the server user or root and not writable by others"
            );
        }
        let directory = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)?;
        let name = path
            .file_name()
            .context("executable filename missing")?
            .to_os_string();
        let file = Self::open_at(&directory, &name)?;
        let metadata = file.metadata()?;
        let running = File::open("/proc/self/exe")?.metadata()?;
        anyhow::ensure!(
            metadata.is_file()
                && metadata.mode() & 0o6022 == 0
                && metadata.mode() & 0o111 != 0
                && metadata.uid() == unsafe { libc::geteuid() }
                && metadata.dev() == running.dev()
                && metadata.ino() == running.ino(),
            "installed executable must be an owned, regular, unmodified binary"
        );
        let mountinfo = std::fs::read("/proc/self/mountinfo")?;
        anyhow::ensure!(
            !is_mount_point(&mountinfo, &path),
            "mounted executables require a manual update"
        );
        let target = Self {
            path,
            directory,
            name,
            identity: (metadata.dev(), metadata.ino()),
            mode: metadata.mode() & 0o777,
        };
        drop(
            target
                .stage()
                .context("executable directory is not writable; update manually")?,
        );
        Ok(target)
    }
    fn open_at(directory: &File, name: &OsStr) -> anyhow::Result<File> {
        let name = CString::new(name.as_bytes())?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        use std::os::fd::FromRawFd;
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    pub fn stage(&self) -> anyhow::Result<tempfile::NamedTempFile> {
        Ok(tempfile::Builder::new()
            .prefix(".firemage-update-")
            .tempfile_in(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))?)
    }
    pub fn ensure_current(&self) -> anyhow::Result<()> {
        let metadata = Self::open_at(&self.directory, &self.name)?.metadata()?;
        let visible = std::fs::symlink_metadata(&self.path)?;
        anyhow::ensure!(
            (metadata.dev(), metadata.ino()) == self.identity
                && (visible.dev(), visible.ino()) == self.identity,
            "installed executable changed during update"
        );
        Ok(())
    }
    pub fn previous(&self) -> anyhow::Result<PathBuf> {
        self.ensure_current()?;
        let mut previous = self.stage()?;
        let mut current = Self::open_at(&self.directory, &self.name)?;
        std::io::copy(&mut current, previous.as_file_mut())?;
        previous
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(self.mode))?;
        previous.as_file().sync_all()?;
        let path = self
            .path
            .parent()
            .context("installed executable has no parent")?
            .join(
                previous
                    .path()
                    .file_name()
                    .context("previous executable has no file name")?,
            );
        previous.keep()?;
        self.directory.sync_all()?;
        Ok(path)
    }
    pub fn replace(&self, stage: &Path) -> anyhow::Result<()> {
        let stage = CString::new(
            stage
                .file_name()
                .context("staged filename missing")?
                .as_bytes(),
        )?;
        let target = CString::new(self.name.as_bytes())?;
        let result = unsafe {
            libc::renameat(
                self.directory.as_raw_fd(),
                stage.as_ptr(),
                self.directory.as_raw_fd(),
                target.as_ptr(),
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        self.directory.sync_all()?;
        Ok(())
    }
}

fn is_mount_point(mountinfo: &[u8], path: &Path) -> bool {
    let mut escaped = Vec::new();
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b' ' => escaped.extend_from_slice(br"\040"),
            b'\t' => escaped.extend_from_slice(br"\011"),
            b'\n' => escaped.extend_from_slice(br"\012"),
            b'\\' => escaped.extend_from_slice(br"\134"),
            byte => escaped.push(*byte),
        }
    }
    mountinfo
        .split(|byte| *byte == b'\n')
        .any(|line| line.split(|byte| *byte == b' ').nth(4) == Some(escaped.as_slice()))
}
#[cfg(test)]
mod tests;
