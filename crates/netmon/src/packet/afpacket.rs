//! AF_PACKET socket bound to one interface, reading both directions.
#![allow(unsafe_code)]
use crate::{
    limits::SOCKET_TIMEOUT_MS,
    sockopt::{self, set_recv_buffer, set_recv_timeout},
};
use std::{ffi::CString, io, mem, os::fd::RawFd, time::Duration};

const RECV_BUFFER: i32 = 4 << 20;

pub(crate) struct RawSocket {
    fd: RawFd,
}

/// One received frame: `len` is the wire length even when the buffer truncated it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub len: usize,
    /// Sent by the host towards the interface (host -> guest on a TAP).
    pub outgoing: bool,
}

impl RawSocket {
    /// Opens and binds before any frame can be delivered, so nothing is missed.
    pub fn open(interface: &str) -> io::Result<Self> {
        let name = interface_name(interface)?;
        let fd = unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = Self { fd };
        let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        if index == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut addr: libc::sockaddr_ll = unsafe { mem::zeroed() };
        addr.sll_family = libc::AF_PACKET as u16;
        addr.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
        addr.sll_ifindex = index as i32;
        let rc = unsafe {
            libc::bind(
                fd,
                &addr as *const libc::sockaddr_ll as *const libc::sockaddr,
                mem::size_of::<libc::sockaddr_ll>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        set_recv_timeout(fd, Duration::from_millis(SOCKET_TIMEOUT_MS))?;
        // The kernel clamps oversized buffers; a refusal is not fatal.
        let _ = set_recv_buffer(fd, RECV_BUFFER);
        Ok(socket)
    }

    /// Capability probe for the socket tests: can this process open AF_PACKET at all?
    #[cfg(test)]
    pub fn probe() -> io::Result<()> {
        let fd = unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe { libc::close(fd) };
        Ok(())
    }

    pub fn recv(&self, buf: &mut [u8]) -> io::Result<Frame> {
        let mut addr: libc::sockaddr_ll = unsafe { mem::zeroed() };
        let mut addr_len = mem::size_of::<libc::sockaddr_ll>() as libc::socklen_t;
        let n = unsafe {
            libc::recvfrom(
                self.fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
                libc::MSG_TRUNC,
                &mut addr as *mut libc::sockaddr_ll as *mut libc::sockaddr,
                &mut addr_len,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Frame {
            len: n as usize,
            outgoing: addr.sll_pkttype == libc::PACKET_OUTGOING,
        })
    }

    /// Kernel-side drops since the last call (the counter resets on read).
    pub fn drops(&self) -> u64 {
        let mut stats: libc::tpacket_stats = unsafe { mem::zeroed() };
        let mut len = mem::size_of::<libc::tpacket_stats>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                self.fd,
                libc::SOL_PACKET,
                libc::PACKET_STATISTICS,
                &mut stats as *mut libc::tpacket_stats as *mut libc::c_void,
                &mut len,
            )
        };
        if rc < 0 {
            return 0;
        }
        u64::from(stats.tp_drops)
    }
}

impl Drop for RawSocket {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

/// Validates a Linux interface name (non-empty, under IFNAMSIZ, no separators or NUL).
fn interface_name(interface: &str) -> io::Result<CString> {
    let valid = !interface.is_empty()
        && interface.len() < libc::IFNAMSIZ
        && !interface
            .bytes()
            .any(|b| b == b'/' || b == b'\0' || b.is_ascii_whitespace());
    if !valid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid interface name {interface:?}"),
        ));
    }
    CString::new(interface).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}

pub(crate) fn is_recv_fatal(err: &io::Error) -> bool {
    sockopt::is_interface_gone(err) || sockopt::is_errno(err, &[libc::EBADF])
}
