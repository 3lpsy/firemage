#![allow(unsafe_code)]
use std::{
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::Path,
};

pub(crate) fn inherited(directory: &Path) -> anyhow::Result<Option<std::fs::File>> {
    let Some(value) = std::env::var_os("FIREMAGE_UPDATE_LOCK_FD") else {
        return Ok(None);
    };
    let Some(journal) = crate::UpdateJournal::read(directory)? else {
        return Ok(None);
    };
    if !matches!(
        journal.phase,
        crate::UpdatePhase::Replaced | crate::UpdatePhase::Migrating
    ) {
        return Ok(None);
    }
    let fd: i32 = value
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("invalid update lock"))?
        .parse()?;
    anyhow::ensure!(fd >= 3, "invalid update lock");
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    anyhow::ensure!(duplicate >= 0, "update lock descriptor is missing");
    let file = unsafe { std::fs::File::from_raw_fd(duplicate) };
    let metadata = file.metadata()?;
    let expected = std::fs::symlink_metadata(directory.join("server.lock"))?;
    anyhow::ensure!(
        metadata.is_file()
            && expected.is_file()
            && metadata.dev() == expected.dev()
            && metadata.ino() == expected.ino(),
        "update lock identity changed"
    );
    file.try_lock()?;
    unsafe {
        libc::close(fd);
    }
    Ok(Some(file))
}
impl crate::Engine {
    /// The same open-file lock survives exec until the replacement adopts it.
    pub fn update_lock(&self) -> anyhow::Result<std::fs::File> {
        let file = self.retained_lock()?;
        let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) };
        anyhow::ensure!(
            result == 0,
            "cannot retain data-directory lock across update"
        );
        Ok(file)
    }
}
