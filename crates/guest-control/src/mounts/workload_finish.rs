#![allow(unsafe_code)]
use std::{fs::File, io, os::fd::AsRawFd, os::unix::fs::MetadataExt};

// The supervisor stays outside the workload group, so descendants cannot write during drain.
pub(super) fn finish(status: std::process::ExitStatus) -> ! {
    eprintln!("[firemage] final mount synchronization started");
    let started = std::time::Instant::now();
    let drained = super::flush::request();
    if let Err(error) = &drained {
        eprintln!(
            "[firemage] final mount synchronization failed after {} ms: {error}",
            started.elapsed().as_millis()
        );
    }
    if drained.is_err() || super::workload_shutdown::is_incomplete() {
        if let Err(error) = warning() {
            eprintln!("[firemage] final mount synchronization warning publication failed: {error}");
        }
        eprintln!(
            "[firemage] final mount synchronization did not complete; workload status is unchanged"
        );
    } else {
        eprintln!(
            "[firemage] final mount synchronization completed after {} ms",
            started.elapsed().as_millis()
        );
    }
    if std::process::id() == 1 {
        eprintln!("[firemage] stopping guest");
        unsafe {
            libc::sync();
            libc::reboot(libc::RB_AUTOBOOT);
        }
        loop {
            std::thread::park();
        }
    }
    use std::os::unix::process::ExitStatusExt;
    std::process::exit(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
    )
}

fn warning() -> io::Result<()> {
    let output =
        firemage_guest_workload::directory_checked("/firemage/output", false, |directory| {
            let metadata = directory.metadata()?;
            if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
                return Err(io::Error::other(
                    "guest output has unsafe ownership or permissions",
                ));
            }
            Ok(())
        })?;
    publish_warning(output)
}

// Keep publication on the validated directory descriptor even if its pathname changes.
fn publish_warning(output: File) -> io::Result<()> {
    use std::{io::Write, os::fd::FromRawFd};
    let temporary = std::ffi::CString::new(format!(".mount-warning-{}", uuid::Uuid::new_v4()))
        .map_err(io::Error::other)?;
    let fd = unsafe {
        libc::openat(
            output.as_raw_fd(),
            temporary.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let result = (|| {
        file.write_all(b"final-sync-incomplete\n")?;
        file.sync_all()?;
        if unsafe {
            libc::renameat(
                output.as_raw_fd(),
                temporary.as_ptr(),
                output.as_raw_fd(),
                c"mount-sync-warning".as_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        output.sync_all()
    })();
    if result.is_err() {
        unsafe {
            libc::unlinkat(output.as_raw_fd(), temporary.as_ptr(), 0);
        }
    }
    result
}

#[cfg(test)]
mod tests;
