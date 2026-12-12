#![allow(unsafe_code)]
use super::coordination::NamespaceLock;
use anyhow::{Context, ensure};
use std::{
    ffi::CString,
    fs::File,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::Path,
};

pub(super) fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub(super) fn open_at(parent: &File, name: &CString, flags: i32) -> std::io::Result<File> {
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600,
        )
    };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

pub(super) fn ensure_directory(file: &File, final_directory: bool) -> anyhow::Result<()> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_dir() && metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
        "routing coordination ancestor must be a root-owned directory without group/other write permissions"
    );
    ensure!(
        !final_directory || metadata.mode() & 0o7777 == 0o755,
        "routing coordination directory must have mode 0755"
    );
    Ok(())
}

pub(super) fn namespace_name() -> anyhow::Result<CString> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let boot = uuid::Uuid::parse_str(boot.trim()).context("invalid kernel boot ID")?;
    let namespace = File::open("/proc/self/ns/net")?.metadata()?;
    Ok(CString::new(format!(
        "lock.{boot}.{}.{}",
        namespace.dev(),
        namespace.ino()
    ))?)
}

// The namespace-specific inode is never unlinked, so independent daemons lock the same file.
pub(super) fn open(provision: bool) -> anyhow::Result<Option<NamespaceLock>> {
    open_at_root(Path::new("/"), provision)
}

pub(super) fn open_at_root(
    root_path: &Path,
    provision: bool,
) -> anyhow::Result<Option<NamespaceLock>> {
    use std::os::unix::ffi::OsStrExt;
    let root = CString::new(root_path.as_os_str().as_bytes())?;
    let descriptor = unsafe {
        libc::open(
            root.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    ensure!(
        descriptor >= 0,
        "cannot open routing coordination root: {}",
        std::io::Error::last_os_error()
    );
    let root = unsafe { File::from_raw_fd(descriptor) };
    ensure_directory(&root, false)?;
    let run = open_at(
        &root,
        &CString::new("run")?,
        libc::O_RDONLY | libc::O_DIRECTORY,
    )?;
    ensure_directory(&run, false)?;
    let directory_name = CString::new("firemage-network")?;
    let directory = match open_at(&run, &directory_name, libc::O_RDONLY | libc::O_DIRECTORY) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && is_root() => {
            if !provision { return Ok(None); }
            let result = unsafe { libc::mkdirat(run.as_raw_fd(), directory_name.as_ptr(), 0o755) };
            ensure!(result == 0 || std::io::Error::last_os_error().kind() == std::io::ErrorKind::AlreadyExists,
                "cannot provision /run/firemage-network: {}", std::io::Error::last_os_error());
            let directory = open_at(&run, &directory_name, libc::O_RDONLY | libc::O_DIRECTORY)?;
            if result == 0 {
                ensure_directory(&directory, false)?;
                ensure!(unsafe { libc::fchmod(directory.as_raw_fd(), 0o755) } == 0,
                    "cannot set protected routing directory permissions: {}", std::io::Error::last_os_error());
            }
            directory
        }
        Err(error) => return Err(error).context("routing coordination /run/firemage-network; administrator must provision the protected directory"),
    };
    ensure_directory(&directory, true)?;
    let name = namespace_name()?;
    let path = root_path.join("run/firemage-network").join(name.to_str()?);
    let file = match open_at(&directory, &name, libc::O_RDWR) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && is_root() => {
            if !provision { return Ok(None); }
            match open_at(&directory, &name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => open_at(&directory, &name, libc::O_RDWR)?,
                Err(error) => return Err(error).with_context(|| format!("cannot provision {}", path.display())),
            }
        }
        Err(error) => return Err(error).with_context(|| format!("administrator must provision {} as root:root 0600 or root:trusted-network-group 0660", path.display())),
    };
    let lock = NamespaceLock {
        root,
        root_path: root_path.into(),
        run,
        directory,
        namespace: File::open("/proc/self/ns/net")?,
        file,
        name,
        path,
    };
    lock.ensure_current()?;
    Ok(Some(lock))
}
