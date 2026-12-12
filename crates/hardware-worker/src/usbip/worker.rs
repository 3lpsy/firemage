#![allow(unsafe_code)]
use std::{
    os::fd::{AsRawFd, OwnedFd},
    sync::Arc,
    time::Duration,
};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::{
    DescriptorLayout, DeviceSession, LayoutObservation, MAX_DESCRIPTOR_BYTES,
};

use super::{
    counters::CounterWriter,
    model::{RawUsbPhase, RawUsbWorkerStatus},
    relay,
};
use crate::{
    channel::Channel,
    message::{Parent, Worker},
};

pub(crate) async fn run(
    channel: Arc<Channel>,
    generation: u64,
    devid: u32,
    length: u32,
    observed: LayoutObservation,
    descriptors: Option<OwnedFd>,
) -> Result<()> {
    ensure!(
        generation > 0 && length as usize <= MAX_DESCRIPTOR_BYTES,
        "invalid raw USB initialization"
    );
    // Confinement precedes descriptor parsing and all USB/IP traffic handling.
    firemage_worker_sandbox::confine(2, 256)?;
    let descriptors =
        descriptors.ok_or_else(|| anyhow::anyhow!("missing raw USB descriptor snapshot"))?;
    let bytes = crate::payload::read_bytes(descriptors, length)?;
    let session = DeviceSession::new(devid, DescriptorLayout::parse(&bytes)?, &observed)?;
    let (counters, kernel, guest) = tokio::time::timeout(Duration::from_secs(5), async {
        let (message, fd) = channel.receive::<Parent>().await?;
        ensure!(
            matches!(message, Parent::RawCounters),
            "missing raw USB counter memory"
        );
        let counters = CounterWriter::open(
            fd.ok_or_else(|| anyhow::anyhow!("missing raw USB counter descriptor"))?,
        )?;
        let (message, fd) = channel.receive::<Parent>().await?;
        ensure!(
            matches!(message, Parent::RawKernel),
            "missing raw USB kernel stream"
        );
        let kernel = stream(fd)?;
        let (message, fd) = channel.receive::<Parent>().await?;
        ensure!(
            matches!(message, Parent::RawGuest),
            "missing raw USB guest stream"
        );
        anyhow::Ok((counters, kernel, stream(fd)?))
    })
    .await??;
    channel.send(&Worker::Ready, None).await?;
    let mut status = RawUsbWorkerStatus::default();
    let result = relay::run(&channel, kernel, guest, session, &mut status, &counters).await;
    if let Err(error) = result {
        status.fail(&error.to_string());
    } else {
        status.phase = RawUsbPhase::Closed;
    }
    counters.publish(&status.counters);
    let _ = tokio::time::timeout(
        Duration::from_millis(250),
        channel.send(&Worker::RawClosed { status }, None),
    )
    .await;
    Ok(())
}

pub(crate) fn ensure_stream(fd: &OwnedFd) -> Result<()> {
    for (option, expected) in [
        (libc::SO_DOMAIN, libc::AF_UNIX),
        (libc::SO_TYPE, libc::SOCK_STREAM),
    ] {
        let mut actual: libc::c_int = 0;
        let mut length = std::mem::size_of_val(&actual) as libc::socklen_t;
        ensure!(
            unsafe {
                libc::getsockopt(
                    fd.as_raw_fd(),
                    libc::SOL_SOCKET,
                    option,
                    (&mut actual as *mut libc::c_int).cast(),
                    &mut length,
                )
            } == 0
                && actual == expected,
            "raw USB requires a connected Unix stream"
        );
    }
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of_val(&address) as libc::socklen_t;
    ensure!(
        unsafe {
            libc::getpeername(
                fd.as_raw_fd(),
                (&mut address as *mut libc::sockaddr_un).cast(),
                &mut length,
            )
        } == 0,
        "raw USB stream is not connected"
    );
    Ok(())
}

fn stream(fd: Option<OwnedFd>) -> Result<tokio::net::UnixStream> {
    let fd = fd.ok_or_else(|| anyhow::anyhow!("missing raw USB stream descriptor"))?;
    ensure_stream(&fd)?;
    ensure!(
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } == 0,
        "cannot protect raw USB descriptor"
    );
    let socket = std::os::unix::net::UnixStream::from(fd);
    socket.set_nonblocking(true)?;
    Ok(tokio::net::UnixStream::from_std(socket)?)
}
