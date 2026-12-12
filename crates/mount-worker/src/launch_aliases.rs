#![allow(unsafe_code)]
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;

pub(crate) struct LaunchAliases {
    pub directory: tempfile::TempDir,
    pub paths: Vec<(i32, CString)>,
}

impl LaunchAliases {
    pub fn prepare(local: bool) -> io::Result<Option<Self>> {
        if unsafe { libc::geteuid() } != 0 {
            return Ok(None);
        }
        let directory = tempfile::Builder::new()
            .prefix("firemage-mount-launch-")
            .tempdir_in("/tmp")?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o711))?;
        let mut paths = Vec::new();
        for (fd, name) in [(4, "state"), (5, "source"), (6, "worker")] {
            if fd == 5 && !local {
                continue;
            }
            let path = directory.path().join(name);
            if fd == 6 {
                std::fs::File::create(&path)?;
            } else {
                std::fs::create_dir(&path)?;
            }
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000))?;
            paths.push((fd, CString::new(path.as_os_str().as_bytes())?));
        }
        Ok(Some(Self { directory, paths }))
    }
}

// Bubblewrap resolves bind-fd paths through realpath, which needs searchable ancestors.
// Private aliases preserve pinned identities without opening up the server data directory.
pub(crate) fn enter(paths: &[(i32, CString)]) -> io::Result<()> {
    // Cloning must precede unshare: inherited FDs refer to the original mount namespace.
    let trees = clone_trees(paths)?;
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(failure(b"mount worker: unshare mount namespace failed\n"));
    }
    if unsafe {
        libc::mount(
            std::ptr::null(),
            c"/".as_ptr(),
            std::ptr::null(),
            libc::MS_PRIVATE | libc::MS_REC,
            std::ptr::null(),
        )
    } != 0
    {
        return Err(failure(b"mount worker: make mounts private failed\n"));
    }
    for ((fd, path), tree) in paths.iter().zip(trees.iter().flatten()) {
        let moved = unsafe {
            libc::syscall(
                libc::SYS_move_mount,
                tree.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_FDCWD,
                path.as_ptr(),
                libc::MOVE_MOUNT_F_EMPTY_PATH,
            )
        };
        let error = if moved != 0 {
            Some(failure(match *fd {
                4 => b"mount worker: attach state alias failed\n",
                5 => b"mount worker: attach source alias failed\n",
                _ => b"mount worker: attach executable alias failed\n",
            }))
        } else {
            None
        };
        if let Some(error) = error {
            return Err(error);
        }
        let alias = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | if *fd == 6 { 0 } else { libc::O_DIRECTORY },
            )
        };
        if alias < 0 {
            return Err(failure(b"mount worker: open mounted alias failed\n"));
        }
        let result = unsafe { libc::dup2(alias, *fd) };
        let error =
            (result < 0).then(|| failure(b"mount worker: duplicate mounted alias failed\n"));
        unsafe { libc::close(alias) };
        if let Some(error) = error {
            return Err(error);
        }
    }
    Ok(())
}

fn clone_trees(paths: &[(i32, CString)]) -> io::Result<[Option<OwnedFd>; 3]> {
    let mut trees = [None, None, None];
    for ((fd, _), slot) in paths.iter().zip(trees.iter_mut()) {
        let tree = unsafe {
            libc::syscall(
                libc::SYS_open_tree,
                *fd,
                c"".as_ptr(),
                libc::OPEN_TREE_CLONE
                    | libc::O_CLOEXEC as u32
                    | libc::AT_EMPTY_PATH as u32
                    | if *fd == 6 {
                        0
                    } else {
                        libc::AT_RECURSIVE as u32
                    },
            )
        } as i32;
        if tree < 0 {
            return Err(failure(b"mount worker: clone pinned mount tree failed\n"));
        }
        *slot = Some(unsafe { OwnedFd::from_raw_fd(tree) });
    }
    Ok(trees)
}

// pre_exec must not allocate or lock stderr; preserve errno before the diagnostic write.
pub(crate) fn failure(stage: &'static [u8]) -> io::Error {
    let error = io::Error::last_os_error();
    unsafe { libc::write(libc::STDERR_FILENO, stage.as_ptr().cast(), stage.len()) };
    error
}
