#![allow(unsafe_code)]
use std::{
    collections::BTreeSet,
    io::{self, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::{Command, Stdio},
};

pub(crate) struct PrivateBus {
    pub config: std::fs::File,
    pub daemon: std::fs::File,
    pub passwd: std::fs::File,
    pub group: std::fs::File,
    pub libraries: BTreeSet<String>,
}
impl PrivateBus {
    pub fn prepare(config: &str, uid: u32, gid: u32) -> io::Result<Self> {
        if config.len() > 16384 {
            return Err(io::Error::other("private bus configuration exceeds limit"));
        }
        let daemon = std::fs::File::open("/usr/bin/dbus-daemon")?;
        let output = Command::new("/usr/bin/ldd")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .arg("/usr/bin/dbus-daemon")
            .stdin(Stdio::null())
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other("cannot resolve private bus libraries"));
        }
        let libraries = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter(|part| part.starts_with('/'))
            .map(str::to_owned)
            .collect();
        let file = sealed_file(config.as_bytes())?;
        let passwd =
            sealed_file(format!("worker:x:{uid}:{gid}:worker:/:/nonexistent\n").as_bytes())?;
        let group = sealed_file(format!("worker:x:{gid}:\n").as_bytes())?;
        Ok(Self {
            config: file,
            daemon,
            passwd,
            group,
            libraries,
        })
    }
}

pub(crate) fn sealed_file(bytes: &[u8]) -> io::Result<std::fs::File> {
    let fd = unsafe {
        libc::memfd_create(
            c"hardware-bus-config".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    file.write_all(bytes)?;
    if unsafe {
        libc::fcntl(
            file.as_raw_fd(),
            libc::F_ADD_SEALS,
            libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    std::io::Seek::rewind(&mut file)?;
    Ok(file)
}
