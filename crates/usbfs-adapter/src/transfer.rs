use crate::{
    abi::{Storage, Urb},
    framing::{number, response, set},
};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::TransferType;

pub(crate) struct Transfer {
    pub sequence: u32,
    pub urb: Storage,
    pub buffer: Vec<u8>,
    pub direction: u32,
    pub setup_bytes: usize,
    pub unlink: Option<u32>,
}
impl Transfer {
    // Both allocations remain pinned until REAP returns this exact URB pointer or the device FD closes.
    pub fn new(frame: &[u8], kind: TransferType) -> Result<Self> {
        ensure!(
            kind != TransferType::Isochronous,
            "ISO transfers require packet-group allocation"
        );
        let direction = number(frame, 12);
        let length = number(frame, 24) as usize;
        let setup_bytes = usize::from(kind == TransferType::Control) * 8;
        let mut buffer = vec![0; length + setup_bytes];
        if setup_bytes > 0 {
            buffer[..8].copy_from_slice(&frame[40..48]);
        }
        if direction == 0 {
            buffer[setup_bytes..].copy_from_slice(&frame[48..48 + length]);
        }
        let flags = number(frame, 20);
        let usbfs_flags = flags & (1 | 2 | 0x80) | if flags & 0x40 != 0 { 0x40 } else { 0 };
        let urb = Storage::Plain(Box::new(Urb {
            kind: match kind {
                TransferType::Interrupt => 1,
                TransferType::Control => 2,
                TransferType::Bulk => 3,
                TransferType::Isochronous => unreachable!(),
            },
            endpoint: number(frame, 16) as u8 | if direction == 1 { 0x80 } else { 0 },
            flags: usbfs_flags,
            buffer: buffer.as_mut_ptr(),
            buffer_length: buffer.len() as i32,
            ..Urb::default()
        }));
        Ok(Self {
            sequence: number(frame, 4),
            urb,
            buffer,
            direction,
            setup_bytes,
            unlink: None,
        })
    }
    pub fn pointer(&mut self) -> *mut libc::c_void {
        (&mut *self.urb as *mut Urb).cast()
    }
    pub fn complete(&self) -> Result<Vec<u8>> {
        if let Some(unlink) = self.unlink {
            return Ok(response(4, unlink, -libc::ECONNRESET));
        }
        ensure!(
            self.urb.actual_length >= 0
                && self.urb.actual_length as usize <= self.buffer.len() - self.setup_bytes,
            "invalid USBFS completion length"
        );
        let actual = self.urb.actual_length as usize;
        let mut frame = response(3, self.sequence, self.urb.status);
        set(&mut frame, 24, actual as u32);
        if self.direction == 1 {
            frame.extend_from_slice(&self.buffer[self.setup_bytes..self.setup_bytes + actual]);
        }
        Ok(frame)
    }
}
