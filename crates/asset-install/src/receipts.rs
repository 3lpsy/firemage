#![allow(unsafe_code)]
use crate::{
    RECEIPT_DIRECTORY,
    directory::{Directory, check},
    install::ensure_private,
};
use anyhow::ensure;
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
};

pub(crate) fn open(guest: &Directory) -> anyhow::Result<Directory> {
    let receipts = guest.ensure_directory(RECEIPT_DIRECTORY.as_bytes(), 0o700, false)?;
    ensure_private(&receipts)?;
    Ok(receipts)
}

pub(crate) fn lock(receipts: &Directory) -> anyhow::Result<File> {
    let raw = check(unsafe {
        libc::openat(
            receipts.fd(),
            c"lock".as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    })?;
    let file = unsafe { File::from_raw_fd(raw) };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.nlink() == 1
            && metadata.mode() & 0o077 == 0,
        "invalid asset installation lock"
    );
    check(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) })?;
    Ok(file)
}

pub(crate) fn is_installed(receipts: &Directory, key: &str) -> anyhow::Result<bool> {
    let name = format!("{key}.done");
    if receipts.stat(name.as_bytes())?.is_none() {
        return Ok(false);
    }
    let mut file = receipts.open_file(name.as_bytes(), libc::O_RDONLY, true)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.nlink() == 1
            && metadata.mode() & 0o077 == 0
            && metadata.len() == 10,
        "invalid asset installation receipt"
    );
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    ensure!(
        bytes == b"installed\n",
        "invalid asset installation receipt"
    );
    Ok(true)
}

pub(crate) fn record(receipts: &Directory, key: &str) -> anyhow::Result<()> {
    let temporary = format!("{key}.tmp");
    if receipts.stat(temporary.as_bytes())?.is_some() {
        receipts.unlink(temporary.as_bytes(), false)?;
    }
    let mut file = receipts.create_file(temporary.as_bytes())?;
    file.write_all(b"installed\n")?;
    file.sync_all()?;
    receipts.rename(
        temporary.as_bytes(),
        receipts,
        format!("{key}.done").as_bytes(),
        false,
    )?;
    receipts.sync()?;
    Ok(())
}
