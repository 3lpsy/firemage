#![allow(unsafe_code)]
use std::{
    io,
    os::fd::{AsRawFd, OwnedFd},
};

pub(crate) const SET_INTERFACE: libc::c_ulong = 0x80085504;
pub(crate) const SET_CONFIGURATION: libc::c_ulong = 0x80045505;
pub(crate) const SUBMIT: libc::c_ulong = 0x8038550a;
pub(crate) const DISCARD: libc::c_ulong = 0x550b;
pub(crate) const REAP: libc::c_ulong = 0x4008550d;
pub(crate) const CLAIM: libc::c_ulong = 0x8004550f;
pub(crate) const RELEASE: libc::c_ulong = 0x80045510;
pub(crate) const RESET: libc::c_ulong = 0x5514;
pub(crate) const CLEAR_HALT: libc::c_ulong = 0x80045515;

#[repr(C)]
#[derive(Default)]
pub(crate) struct Urb {
    pub kind: u8,
    pub endpoint: u8,
    pub status: i32,
    pub flags: u32,
    pub buffer: *mut u8,
    pub buffer_length: i32,
    pub actual_length: i32,
    pub start_frame: i32,
    pub packets: i32,
    pub error_count: i32,
    pub signal: u32,
    pub context: *mut libc::c_void,
}

// The owning device file is closed before any unreaped allocation may be freed.
pub(crate) struct Device(pub Option<OwnedFd>);
impl Device {
    pub fn fd(&self) -> io::Result<i32> {
        self.0
            .as_ref()
            .map(AsRawFd::as_raw_fd)
            .ok_or_else(|| io::Error::other("USBFS device is closed"))
    }
    pub fn value(&self, command: libc::c_ulong, mut value: u32) -> io::Result<()> {
        self.ioctl(command, (&mut value as *mut u32).cast())
    }
    pub fn ioctl(&self, command: libc::c_ulong, pointer: *mut libc::c_void) -> io::Result<()> {
        if unsafe { libc::ioctl(self.fd()?, command, pointer) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    pub fn reap(&self) -> io::Result<Option<usize>> {
        let mut pointer: *mut Urb = std::ptr::null_mut();
        match self.ioctl(REAP, (&mut pointer as *mut *mut Urb).cast()) {
            Ok(()) => Ok(Some(pointer as usize)),
            Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct IsoPacket {
    pub length: u32,
    pub actual_length: u32,
    pub status: i32,
}

#[repr(C)]
pub(crate) struct IsoUrb {
    pub header: Urb,
    pub packets: [IsoPacket; 128],
}

pub(crate) enum Storage {
    Plain(Box<Urb>),
    Iso(Box<IsoUrb>),
}
impl std::ops::Deref for Storage {
    type Target = Urb;
    fn deref(&self) -> &Urb {
        match self {
            Self::Plain(urb) => urb,
            Self::Iso(urb) => &urb.header,
        }
    }
}
impl std::ops::DerefMut for Storage {
    fn deref_mut(&mut self) -> &mut Urb {
        match self {
            Self::Plain(urb) => urb,
            Self::Iso(urb) => &mut urb.header,
        }
    }
}
impl Storage {
    pub fn packets(&self) -> &[IsoPacket] {
        match self {
            Self::Plain(_) => &[],
            Self::Iso(urb) => &urb.packets[..urb.header.packets as usize],
        }
    }
    pub fn packets_mut(&mut self) -> &mut [IsoPacket] {
        match self {
            Self::Plain(_) => &mut [],
            Self::Iso(urb) => &mut urb.packets[..urb.header.packets as usize],
        }
    }
}
