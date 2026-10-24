use crate::{UsbHost, directory::Directory};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(crate) use crate::claims::claim_lock;

/// Exclusive block opens see mounts in every namespace and prevent new mounts through unbind.
pub(crate) fn ensure_idle(host: &UsbHost, device: &Directory) -> Result<Vec<File>> {
    check_resources(host, device, None)
}

pub(crate) fn ensure_still_idle(
    host: &UsbHost,
    device: &Directory,
    retained: &[File],
) -> Result<()> {
    check_resources(host, device, Some(retained)).map(|_| ())
}

fn check_resources(
    host: &UsbHost,
    device: &Directory,
    retained: Option<&[File]>,
) -> Result<Vec<File>> {
    let mut pending = vec![Directory::open(&device.path)?];
    let mut claims = Vec::new();
    let mut visited = 0;
    let mut disks = std::collections::BTreeSet::new();
    while let Some(directory) = pending.pop() {
        visited += 1;
        ensure!(visited <= 4096, "USB resource topology exceeds limit");
        for name in directory.entries(1024)? {
            let child = match directory.child(&name) {
                Ok(child) => child,
                Err(error)
                    if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                        matches!(
                            error.raw_os_error(),
                            Some(libc::ENOTDIR | libc::ELOOP | libc::ENOENT)
                        )
                    }) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            if name == "net" {
                ensure_network_idle(&child)?;
            } else if name == "block" {
                for disk in child.entries(256)? {
                    let disk = child.child(&disk)?;
                    if let Some(retained) = retained {
                        let number = inspect_block(&disk)?;
                        ensure!(
                            retained.iter().any(|file| file
                                .metadata()
                                .is_ok_and(|metadata| metadata.rdev() == number)),
                            "USB block topology changed before takeover"
                        );
                        ensure!(disks.insert(number), "duplicate USB block identity");
                    } else {
                        claims.push(claim_block(host, &disk)?);
                    }
                }
            } else {
                pending.push(child);
            }
        }
    }
    ensure!(
        retained.is_none_or(|files| disks.len() == files.len()),
        "USB block topology changed before takeover"
    );
    Ok(claims)
}

fn ensure_network_idle(directory: &Directory) -> Result<()> {
    let before = directory.metadata()?;
    let mut visible = 0;
    for name in directory.entries(256)? {
        let interface = directory.child(&name)?;
        ensure!(
            interface.number("flags", 16)? & libc::IFF_UP as u64 == 0,
            "USB network interface is active; take it down before attachment"
        );
        visible += 1;
    }
    let after = directory.metadata()?;
    ensure_visible_interfaces(before.nlink(), after.nlink(), visible)
}

pub(crate) fn ensure_visible_interfaces(before: u64, after: u64, visible: u64) -> Result<()> {
    // kernfs counts namespace-hidden children in nlink; an incomplete namespace view fails closed.
    ensure!(
        visible > 0 && before == after && before == visible + 2,
        "USB network interfaces are hidden in another namespace or changing"
    );
    Ok(())
}

fn inspect_block(disk: &Directory) -> Result<libc::dev_t> {
    ensure!(
        disk.optional_text("partition")?.is_none(),
        "USB block claim requires a whole disk"
    );
    let mut pending = vec![Directory::open(&disk.path)?];
    let mut count = 0;
    while let Some(part) = pending.pop() {
        count += 1;
        ensure!(count <= 256, "USB partition count exceeds limit");
        ensure!(
            part.child("holders")?.entries(256)?.is_empty(),
            "USB storage has active block holders"
        );
        for name in part.entries(512)? {
            if let Ok(child) = part.child(&name)
                && child.optional_text("partition")?.is_some()
            {
                pending.push(child);
            }
        }
    }
    let value = disk.text("dev")?;
    let (major, minor) = value
        .split_once(':')
        .context("invalid USB block device number")?;
    Ok(libc::makedev(major.parse()?, minor.parse()?))
}

fn claim_block(host: &UsbHost, disk: &Directory) -> Result<File> {
    let number = inspect_block(disk)?;
    let value = format!("{}:{}", libc::major(number), libc::minor(number));
    let root = if host.is_fixture {
        host.sysfs.join("dev/block")
    } else {
        PathBuf::from("/dev/block")
    };
    let path = root.join(&value).canonicalize()?;
    ensure!(
        host.is_fixture || path.starts_with(Path::new("/dev")),
        "USB block node escaped /dev"
    );
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
        .context("USB storage is busy; unmount filesystems and stop swap before attachment")?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.file_type().is_block_device() && metadata.rdev() == number,
        "USB block node identity changed"
    );
    Ok(file)
}
