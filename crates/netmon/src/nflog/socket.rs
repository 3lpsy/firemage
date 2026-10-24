//! NETLINK_NETFILTER socket bound to one nflog group.
use crate::{
    limits::SOCKET_TIMEOUT_MS,
    sockopt::{self, set_recv_buffer, set_recv_timeout},
};
use netlink_packet_netfilter::{
    NetfilterProtoFamily,
    nflog::{ConfigCmd, ConfigMode, ConfigNla, config_request},
};
use nix::sys::socket::{
    self, AddressFamily, MsgFlags, NetlinkAddr, SockFlag, SockProtocol, SockType,
};
use std::{
    fmt, io,
    os::fd::{AsRawFd, OwnedFd},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

const RECV_BUFFER: i32 = 1 << 20;
const COPY_RANGE: u32 = 128;
const PROBE_GROUP: u16 = 65534;

#[derive(Debug)]
pub enum OpenError {
    /// Another socket owns the group; retry with the next one.
    GroupBusy,
    /// nfnetlink_log is not available on this kernel.
    Unavailable(io::Error),
    Other(anyhow::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GroupBusy => write!(f, "nflog group is already bound"),
            Self::Unavailable(err) => write!(f, "nflog unavailable: {err}"),
            Self::Other(err) => write!(f, "nflog: {err:#}"),
        }
    }
}

impl std::error::Error for OpenError {}

pub struct Socket {
    inner: OwnedFd,
    group: u16,
    sequence: AtomicU32,
}

impl Socket {
    /// Opens the socket and binds the group in packet copy mode (128 bytes per packet).
    pub fn open(group: u16) -> Result<Socket, OpenError> {
        let inner = open_netlink().map_err(classify_io)?;
        let fd = inner.as_raw_fd();
        let _ = set_recv_buffer(fd, RECV_BUFFER);
        set_recv_timeout(fd, Duration::from_millis(SOCKET_TIMEOUT_MS)).map_err(classify_io)?;
        let socket = Socket {
            inner,
            group,
            sequence: AtomicU32::new(1),
        };
        // PF_BIND is a legacy no-op on current kernels; only a refused capability matters.
        match socket.config("pf-bind", 0, vec![ConfigNla::Cmd(ConfigCmd::PfBind)]) {
            Ok(()) | Err(OpenError::Other(_)) => {}
            Err(err) => return Err(err),
        }
        socket.config("bind", group, vec![ConfigNla::Cmd(ConfigCmd::Bind)])?;
        socket.config(
            "mode",
            group,
            vec![ConfigNla::Mode(ConfigMode::new_packet(COPY_RANGE))],
        )?;
        Ok(socket)
    }

    pub fn group(&self) -> u16 {
        self.group
    }

    pub fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        sockopt::recv(self.inner.as_raw_fd(), buf, 0)
    }

    pub fn unbind(&self) -> Result<(), OpenError> {
        self.unbind_and_drain(|_| {}).map(|_| ())
    }

    pub(super) fn unbind_and_drain(&self, packets: impl FnMut(&[u8])) -> Result<u64, OpenError> {
        self.config_with_packets(
            "unbind",
            self.group,
            vec![ConfigNla::Cmd(ConfigCmd::Unbind)],
            packets,
        )
    }

    fn config(&self, step: &str, group: u16, nlas: Vec<ConfigNla>) -> Result<(), OpenError> {
        self.config_with_packets(step, group, nlas, |_| {})
            .map(|_| ())
    }

    /// Config replies can be interleaved with packets; only the matching ACK completes a request.
    fn config_with_packets(
        &self,
        step: &str,
        group: u16,
        nlas: Vec<ConfigNla>,
        packets: impl FnMut(&[u8]),
    ) -> Result<u64, OpenError> {
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let mut request = config_request(NetfilterProtoFamily::Unspec, group, nlas);
        request.header.sequence_number = sequence;
        let mut buf = vec![0u8; request.buffer_len()];
        request.serialize(&mut buf);
        socket::send(self.inner.as_raw_fd(), &buf, MsgFlags::empty())
            .map_err(|err| step_error(step, classify_io(err.into())))?;
        super::ack::receive(sequence, |buffer| self.recv(buffer), packets)
            .map_err(|err| step_error(step, classify_io(err)))
    }
}

pub(super) fn open_netlink() -> io::Result<OwnedFd> {
    let socket = socket::socket(
        AddressFamily::Netlink,
        SockType::Datagram,
        SockFlag::SOCK_CLOEXEC,
        SockProtocol::NetlinkNetFilter,
    )?;
    socket::bind(socket.as_raw_fd(), &NetlinkAddr::new(0, 0))?;
    Ok(socket)
}

fn step_error(step: &str, err: OpenError) -> OpenError {
    match err {
        OpenError::Other(err) => OpenError::Other(err.context(format!("nflog {step}"))),
        other => other,
    }
}

fn classify_io(err: io::Error) -> OpenError {
    if sockopt::is_errno(&err, &[libc::EEXIST]) {
        OpenError::GroupBusy
    } else if sockopt::is_errno(
        &err,
        &[libc::ENOENT, libc::EPROTONOSUPPORT, libc::EAFNOSUPPORT],
    ) {
        OpenError::Unavailable(err)
    } else {
        OpenError::Other(err.into())
    }
}

/// Preflight: binds and unbinds a reserved group; the message names the failing step.
pub fn probe() -> Result<(), String> {
    let socket = Socket::open(PROBE_GROUP).map_err(|err| err.to_string())?;
    socket
        .unbind()
        .map_err(|err| format!("nflog unbind: {err}"))
}
