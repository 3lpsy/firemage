#![allow(unsafe_code)]
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    fs::{File, Metadata},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

pub(crate) struct Directory {
    file: File,
    pub path: PathBuf,
}

impl Directory {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| format!("open USB sysfs directory {}", path.display()))?;
        Ok(Self {
            file,
            path: path.into(),
        })
    }

    pub fn metadata(&self) -> Result<Metadata> {
        Ok(self.file.metadata()?)
    }

    pub fn ensure_sysfs(&self) -> Result<()> {
        let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // The live descriptor pins the mount being checked; no path is reopened here.
        ensure!(
            unsafe { libc::fstatfs(self.file.as_raw_fd(), stat.as_mut_ptr()) } == 0,
            "cannot inspect USB sysfs mount"
        );
        let stat = unsafe { stat.assume_init() };
        let metadata = self.metadata()?;
        ensure!(
            stat.f_type == libc::SYSFS_MAGIC && metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
            "USB inventory requires root-owned sysfs"
        );
        Ok(())
    }

    pub(crate) fn open_attribute(&self, name: &str, flags: i32) -> Result<File> {
        ensure!(
            !name.is_empty()
                && name.len() <= 255
                && !name.contains('/')
                && name != "."
                && name != "..",
            "invalid USB sysfs attribute"
        );
        let name = CString::new(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = file.metadata()?;
        ensure!(
            metadata.uid() == self.metadata()?.uid() && metadata.mode() & 0o022 == 0,
            "USB sysfs attribute must retain its trusted owner and write permissions"
        );
        ensure!(
            if flags & libc::O_DIRECTORY != 0 {
                metadata.is_dir()
            } else {
                metadata.is_file()
            },
            "USB sysfs attribute has an unexpected type"
        );
        Ok(file)
    }

    pub fn read(&self, name: &str, limit: usize) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.open_attribute(name, libc::O_RDONLY)?
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= limit, "USB sysfs attribute exceeds limit");
        Ok(bytes)
    }

    pub fn text(&self, name: &str) -> Result<String> {
        Ok(String::from_utf8(self.read(name, 4096)?)?.trim().to_owned())
    }

    pub fn optional_text(&self, name: &str) -> Result<Option<String>> {
        match self.text(name) {
            Ok(value) => Ok((!value.is_empty()).then_some(value)),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub fn number(&self, name: &str, radix: u32) -> Result<u64> {
        let value = self.text(name)?;
        Ok(u64::from_str_radix(
            value.strip_prefix("0x").unwrap_or(&value),
            radix,
        )?)
    }

    pub fn child(&self, name: &str) -> Result<Self> {
        let file = self.open_attribute(name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        Ok(Self {
            file,
            path: self.path.join(name),
        })
    }

    pub fn entries(&self, limit: usize) -> Result<Vec<String>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", self.file.as_raw_fd()))? {
            let name = entry?
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid sysfs name"))?;
            ensure!(entries.len() < limit, "USB sysfs directory exceeds limit");
            entries.push(name);
        }
        Ok(entries)
    }
}
