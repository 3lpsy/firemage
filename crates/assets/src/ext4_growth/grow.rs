#![allow(unsafe_code)]
use super::inspect::{filesystem_bytes, lock_marker, marker_path, open_disk, target_bytes};
use anyhow::Context;
use std::{
    fs::{File, OpenOptions},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
};

/// Grows a private, unmounted ext4 disk in place. The caller holds its VM lock and has
/// verified that no VMM owns the disk; failures retain a durable marker for the next retry.
pub async fn grow_ext4(path: &Path, size_mib: u64) -> anyhow::Result<()> {
    let path = std::path::absolute(path)?;
    let path = path.as_path();
    if !super::is_ext4_growth_required(path, size_mib)? {
        return Ok(());
    }
    let target = target_bytes(size_mib)?;
    let disk = open_disk(path, true)?;
    let parent = std::fs::File::open(path.parent().context("root disk needs a parent")?)?;
    let marker = marker_path(path);
    let journal = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&marker)?;
    let journal = lock_marker(journal)?;
    journal.sync_all()?;
    parent.sync_all()?;

    // The marker reaches disk before either filesystem repair or sparse-file extension.
    check(path, &journal).await?;
    disk.set_len(target)?;
    disk.sync_all()?;
    run("resize2fs", path, &[], &[0], &journal).await?;
    check(path, &journal).await?;
    anyhow::ensure!(
        disk.metadata()?.len() == target && filesystem_bytes(&disk)? == target,
        "root filesystem did not reach its requested size"
    );
    disk.sync_all()?;
    std::fs::remove_file(marker)?;
    parent.sync_all()?;
    Ok(())
}

async fn check(path: &Path, journal: &File) -> anyhow::Result<()> {
    // Preen only repairs problems e2fsck considers safe; other damage needs an operator.
    run("e2fsck", path, &["-p", "-f"], &[0, 1], journal).await
}

async fn run(
    program: &str,
    path: &Path,
    args: &[&str],
    success: &[i32],
    journal: &File,
) -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt;
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .arg(path)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // An orphaned tool retains the marker lock after daemon death, blocking concurrent recovery.
    let fd = journal.as_raw_fd();
    unsafe {
        command.pre_exec(move || {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let mut stdout = child.stdout.take().context("missing resize stdout")?;
    let mut stderr = child.stderr.take().context("missing resize stderr")?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = tokio::time::timeout(std::time::Duration::from_secs(600), async {
        tokio::try_join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        )
    })
    .await;
    let status = match result {
        Ok(Ok((status, _, _))) => status,
        error => {
            // Reap the writer before returning and releasing the caller's VM lock.
            child.kill().await?;
            return match error {
                Ok(Err(error)) => Err(error.into()),
                _ => anyhow::bail!("{program} exceeded ten minutes; root resize remains pending"),
            };
        }
    };
    anyhow::ensure!(
        status.code().is_some_and(|code| success.contains(&code)),
        "{program} failed; root resize remains pending: {} {}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    Ok(())
}
