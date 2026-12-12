#![allow(unsafe_code)]
use super::{View, invalid, storage};
use crate::mounts::{mountinfo::Snapshot, topology::mount_id};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
};

pub(super) fn open(path: &str) -> io::Result<File> {
    // Every component is opened without following symlinks; this never creates a root.
    let mut directory = File::open("/")?;
    let mut names = path
        .strip_prefix('/')
        .ok_or_else(invalid)?
        .split('/')
        .peekable();
    while let Some(name) = names.next() {
        if name.is_empty() || name == "." || name == ".." {
            return Err(invalid());
        }
        let name = CString::new(name)?;
        use std::os::fd::FromRawFd;
        // Ancestors need only search permission, as in path resolution; the root is read.
        let access = if names.peek().is_none() {
            libc::O_RDONLY
        } else {
            libc::O_PATH
        };
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                access | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        directory = unsafe { File::from_raw_fd(fd) };
    }
    Ok(directory)
}

pub(super) fn create(destination: &str, original: &File) -> io::Result<View> {
    let backing = format!("{}/{}", storage::DIRECTORY, uuid::Uuid::new_v4());
    let empty = firemage_guest_workload::directory(&backing, true)?;
    let original_metadata = original.metadata()?;
    let mut mounted = Vec::new();
    let result = (|| {
        bind(original, &empty)?;
        let writable = open(&backing)?;
        mounted.push((backing.clone(), mount_id(&writable)?));
        bind(&writable, original)?;
        let view = open(destination)?;
        mounted.push((destination.to_owned(), mount_id(&view)?));
        let record = Snapshot::read()?;
        let flags = record
            .records
            .get(&mount_id(&view)?)
            .ok_or_else(invalid)?
            .flags;
        mount(
            None,
            &view,
            libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY | flags,
        )?;
        Ok(View {
            destination: destination.into(),
            backing: backing.clone(),
            device: original_metadata.dev(),
            inode: original_metadata.ino(),
            original_mount: mount_id(original)?,
            backing_mount: mount_id(&writable)?,
            destination_mount: mount_id(&view)?,
        })
    })();
    match result {
        Ok(view) => Ok(view),
        Err(error) => {
            let failed = mounted.into_iter().rev().fold(false, |failed, (path, id)| {
                unmount(&path, id, original_metadata.dev(), original_metadata.ino()).is_err()
                    || failed
            });
            if failed {
                Err(io::Error::other(format!(
                    "{error}; partial read-only mount setup requires VM restart"
                )))
            } else {
                let _ = std::fs::remove_dir(&backing);
                Err(error)
            }
        }
    }
}

fn bind(source: &File, target: &File) -> io::Result<()> {
    mount(Some(source), target, libc::MS_BIND)
}

fn mount(source: Option<&File>, target: &File, flags: libc::c_ulong) -> io::Result<()> {
    let path = |file: &File| {
        CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(io::Error::other)
    };
    let source = source.map(path).transpose()?;
    let target = path(target)?;
    if unsafe {
        libc::mount(
            source.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            target.as_ptr(),
            std::ptr::null(),
            flags,
            std::ptr::null(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn remove(view: &View) -> io::Result<()> {
    unmount(
        &view.destination,
        view.destination_mount,
        view.device,
        view.inode,
    )?;
    unmount(&view.backing, view.backing_mount, view.device, view.inode)?;
    std::fs::remove_dir(&view.backing)
}

fn unmount(path: &str, id: u64, device: u64, inode: u64) -> io::Result<()> {
    let directory = open(path)?;
    let metadata = directory.metadata()?;
    if mount_id(&directory)? != id || metadata.dev() != device || metadata.ino() != inode {
        return Err(invalid());
    }
    // Rollback runs before workload admission; release our reference before normal unmount.
    drop(directory);
    let target = CString::new(path)?;
    if unsafe { libc::umount2(target.as_ptr(), libc::UMOUNT_NOFOLLOW) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
