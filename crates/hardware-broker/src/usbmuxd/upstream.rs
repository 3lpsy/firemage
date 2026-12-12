#![allow(unsafe_code)]
use super::UsbmuxdObservation;
use anyhow::{Result, ensure};
use firemage_hardware_usbmuxd::{Frame, MAX_REPLY, Stream, UsbmuxdRequest, plist::Value};
use std::{
    future::Future,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
pub struct UsbmuxdConnection {
    pub stream: Stream,
    pub shutdown: Arc<OwnedFd>,
}
pub trait UsbmuxdBackend: Send + Sync {
    fn value<'a>(
        &'a self,
        observation: Option<&'a UsbmuxdObservation>,
        request: UsbmuxdRequest,
        fence: &'a crate::HardwareFence,
    ) -> BackendFuture<'a, Value>;
    fn connect<'a>(
        &'a self,
        observation: &'a UsbmuxdObservation,
        port: u16,
        fence: &'a crate::HardwareFence,
    ) -> BackendFuture<'a, UsbmuxdConnection>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbmuxdPeer {
    pid: i32,
    uid: u32,
    gid: u32,
    start: u64,
}
impl UsbmuxdPeer {
    pub fn read(stream: &tokio::net::UnixStream) -> Result<Self> {
        let credentials = stream.peer_cred()?;
        let pid = credentials
            .pid()
            .ok_or_else(|| anyhow::anyhow!("usbmuxd daemon identity unavailable"))?;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let fields: Vec<_> = stat
            .rsplit_once(')')
            .ok_or_else(|| anyhow::anyhow!("invalid usbmuxd daemon identity"))?
            .1
            .split_whitespace()
            .collect();
        let start = fields
            .get(19)
            .ok_or_else(|| anyhow::anyhow!("invalid usbmuxd daemon identity"))?
            .parse()?;
        Ok(Self {
            pid,
            uid: credentials.uid(),
            gid: credentials.gid(),
            start,
        })
    }
}

pub struct HostUsbmuxdBackend {
    endpoint: firemage_unix_tunnel::HostEndpoint,
    peer: UsbmuxdPeer,
    socket: super::socket::SocketIdentity,
    cancel: CancellationToken,
}
impl HostUsbmuxdBackend {
    pub(super) fn new(
        endpoint: firemage_unix_tunnel::HostEndpoint,
        watcher: &tokio::net::UnixStream,
        socket: super::socket::SocketIdentity,
        cancel: CancellationToken,
    ) -> Result<Self> {
        endpoint.ensure_valid()?;
        ensure!(
            socket.is_current(&endpoint.path),
            "usbmuxd socket epoch changed"
        );
        Ok(Self {
            endpoint,
            peer: UsbmuxdPeer::read(watcher)?,
            socket,
            cancel,
        })
    }
    pub(super) fn is_current_endpoint(&self) -> bool {
        !self.cancel.is_cancelled() && self.socket.is_current(&self.endpoint.path)
    }
    pub(super) fn revoke(&self) {
        self.cancel.cancel();
    }
    async fn open(&self) -> Result<tokio::net::UnixStream> {
        ensure!(self.is_current_endpoint(), "usbmuxd socket epoch changed");
        let stream = firemage_unix_tunnel::connect_endpoint(&self.endpoint, &self.cancel).await?;
        ensure!(
            UsbmuxdPeer::read(&stream)? == self.peer && self.is_current_endpoint(),
            "usbmuxd daemon epoch changed"
        );
        Ok(stream)
    }
    async fn request(
        &self,
        request: UsbmuxdRequest,
        fence: &crate::HardwareFence,
    ) -> Result<(tokio::net::UnixStream, Value, Arc<OwnedFd>)> {
        fence.ensure_open()?;
        let mut stream = self.open().await?;
        let fd = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        ensure!(fd >= 0, "cannot retain usbmuxd shutdown handle");
        let shutdown = fence.retain(unsafe { OwnedFd::from_raw_fd(fd) })?;
        Frame {
            tag: 1,
            value: request.value(),
        }
        .write(&mut stream)
        .await?;
        let reply = Frame::read(&mut stream, MAX_REPLY).await?;
        ensure!(
            reply.tag == 1 && self.is_current_endpoint(),
            "usbmuxd daemon reply expired"
        );
        Ok((stream, reply.value, shutdown))
    }
}
impl UsbmuxdBackend for HostUsbmuxdBackend {
    fn value<'a>(
        &'a self,
        _observation: Option<&'a UsbmuxdObservation>,
        request: UsbmuxdRequest,
        fence: &'a crate::HardwareFence,
    ) -> BackendFuture<'a, Value> {
        Box::pin(async move {
            ensure!(
                matches!(
                    request,
                    UsbmuxdRequest::ReadPairRecord { .. } | UsbmuxdRequest::ReadBuid
                ),
                "invalid usbmuxd broker operation"
            );
            let (_, reply, _shutdown) = tokio::time::timeout(
                Duration::from_secs(10),
                self.request(request.clone(), fence),
            )
            .await??;
            fence.ensure_open()?;
            let (field, value) = match request {
                UsbmuxdRequest::ReadPairRecord { .. } => {
                    let value = reply.get("PairRecordData")?;
                    ensure!(matches!(value, Value::Data(_)), "invalid pairing response");
                    ("PairRecordData", value.clone())
                }
                _ => {
                    let value = reply.get("BUID")?.string()?;
                    ensure!(
                        !value.is_empty()
                            && value.len() <= 128
                            && value
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                        "invalid usbmuxd backend identifier"
                    );
                    ("BUID", Value::String(value.into()))
                }
            };
            Ok(Value::dict([(field, value)]))
        })
    }
    fn connect<'a>(
        &'a self,
        observation: &'a UsbmuxdObservation,
        port: u16,
        fence: &'a crate::HardwareFence,
    ) -> BackendFuture<'a, UsbmuxdConnection> {
        Box::pin(async move {
            fence.ensure_open()?;
            let (stream, reply, shutdown) = tokio::time::timeout(
                Duration::from_secs(10),
                self.request(
                    UsbmuxdRequest::Connect {
                        device: observation.upstream_id,
                        port,
                    },
                    fence,
                ),
            )
            .await??;
            ensure!(
                reply.get("MessageType")?.string()? == "Result"
                    && reply.get("Number")?.integer()? == 0,
                "usbmuxd device connection unavailable"
            );
            fence.ensure_open()?;
            Ok(UsbmuxdConnection {
                stream: Box::new(stream),
                shutdown,
            })
        })
    }
}
