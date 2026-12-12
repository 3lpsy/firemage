#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use firemage_worker_sandbox::channel;
use std::os::{
    fd::{AsRawFd, FromRawFd, OwnedFd},
    unix::net::{UnixDatagram, UnixStream},
};

pub(super) fn ensure_device(fd: &OwnedFd) -> Result<()> {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) } == 0
            && stat.st_mode & libc::S_IFMT == libc::S_IFCHR
            && libc::major(stat.st_rdev) == 189,
        "USBFS requires an exact USB character device"
    );
    Ok(())
}

pub fn run_inherited_usbfs() -> Result<()> {
    let channel = unsafe { UnixDatagram::from_raw_fd(3) };
    channel.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut descriptors = Vec::new();
    for name in ["device", "wire", "observer"] {
        let (message, fd) = channel::receive(&channel, 32)?;
        ensure!(
            serde_json::from_slice::<String>(&message)? == name,
            "unexpected USBFS initialization"
        );
        descriptors.push(fd.ok_or_else(|| anyhow::anyhow!("USBFS descriptor missing"))?);
    }
    let [device, wire, observer] = descriptors
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected three USBFS descriptors"))?;
    ensure_device(&device)?;
    super::super::usbip::worker::ensure_stream(&wire)?;
    super::super::usbip::worker::ensure_stream(&observer)?;
    firemage_worker_sandbox::confine_usbfs(device.as_raw_fd(), 256)?;
    let mut observer = firemage_usbfs_adapter::Observer::new(UnixStream::from(observer))?;
    let initial = observer.initial()?;
    firemage_usbfs_adapter::run(
        device,
        UnixStream::from(wire),
        initial,
        observer,
        move || {
            ensure!(
                channel.send(b"\"ready\"")? == 7,
                "partial USBFS readiness message"
            );
            // USBFS confinement forbids SCM_RIGHTS; this initialization endpoint has no later use.
            drop(channel);
            Ok(())
        },
    )
}
