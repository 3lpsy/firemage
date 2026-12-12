#![allow(unsafe_code)]
use super::{
    ProgressView,
    deadline::{REQUEST_DEADLINE, Socket},
    wire,
};
use std::{
    fs::File,
    io,
    os::{
        fd::AsRawFd,
        unix::{fs::MetadataExt, net::UnixListener},
    },
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

pub(super) const DIRECTORY: &str = "/run/firemage-mount-status";
pub(super) const SOCKET: &str = "/run/firemage-mount-status/status.sock";
const NAME: &std::ffi::CStr = c"status.sock";
const READERS: usize = 8;

pub(crate) fn serve(view: Arc<ProgressView>) -> io::Result<()> {
    firemage_guest_workload::ensure_root()?;
    let helper_parent =
        firemage_guest_workload::directory_checked("/firemage", false, ensure_directory)?;
    let mode = helper_parent.metadata()?.mode() & 0o7777;
    if unsafe { libc::fchmod(helper_parent.as_raw_fd(), mode | 0o111) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let directory = firemage_guest_workload::directory_checked(DIRECTORY, false, ensure_directory)?;
    if directory.metadata()?.mode() & 0o777 != 0o755 {
        return Err(io::Error::other(
            "mount status directory must have mode 0755",
        ));
    }
    let socket = bind(&directory)?;
    std::thread::Builder::new()
        .name("mount-status".into())
        .spawn(move || {
            let _directory = directory;
            let readers = Arc::new(AtomicUsize::new(0));
            for stream in socket.incoming() {
                let Ok(stream) = stream else {
                    break;
                };
                if readers
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                        (count < READERS).then_some(count + 1)
                    })
                    .is_err()
                {
                    continue;
                }
                let permit = Permit(readers.clone());
                let view = view.clone();
                let _ = std::thread::Builder::new()
                    .name("mount-status-reader".into())
                    .spawn(move || {
                        let _permit = permit;
                        let _ = Socket::new(stream, REQUEST_DEADLINE).and_then(|mut stream| {
                            wire::read_query(&mut stream)?;
                            wire::write_bytes(&mut stream, &view.snapshot()?.bytes)
                        });
                    });
            }
        })?;
    Ok(())
}

fn ensure_directory(directory: &File) -> io::Result<()> {
    let metadata = directory.metadata()?;
    if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "mount status directory has unsafe ownership or permissions",
        ));
    }
    Ok(())
}

// Both retirement and binding use the pinned directory, even if its pathname changes.
pub(super) fn bind(directory: &File) -> io::Result<UnixListener> {
    bind_using(directory, 0)
}

#[cfg(test)]
pub(super) fn bind_for_test(directory: &File) -> io::Result<UnixListener> {
    bind_using(directory, unsafe { libc::geteuid() })
}

fn bind_using(directory: &File, owner: u32) -> io::Result<UnixListener> {
    retire(directory, owner)?;
    let path = format!("/proc/self/fd/{}/status.sock", directory.as_raw_fd());
    let listener = UnixListener::bind(Path::new(&path))?;
    if unsafe { libc::fchmodat(directory.as_raw_fd(), NAME.as_ptr(), 0o666, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let metadata = socket_metadata(directory)?
        .ok_or_else(|| io::Error::other("mount status socket disappeared"))?;
    if metadata.st_uid != owner
        || metadata.st_mode & libc::S_IFMT != libc::S_IFSOCK
        || metadata.st_mode & 0o777 != 0o666
    {
        return Err(io::Error::other("mount status socket has unsafe identity"));
    }
    Ok(listener)
}

fn retire(directory: &File, owner: u32) -> io::Result<()> {
    let Some(metadata) = socket_metadata(directory)? else {
        return Ok(());
    };
    if metadata.st_uid != owner || metadata.st_mode & libc::S_IFMT != libc::S_IFSOCK {
        return Err(io::Error::other(
            "refusing to replace an unowned mount status socket",
        ));
    }
    if unsafe { libc::unlinkat(directory.as_raw_fd(), NAME.as_ptr(), 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn socket_metadata(directory: &File) -> io::Result<Option<libc::stat>> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::zeroed();
    if unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            NAME.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } == 0
    {
        return Ok(Some(unsafe { metadata.assume_init() }));
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::NotFound {
        Ok(None)
    } else {
        Err(error)
    }
}

struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
