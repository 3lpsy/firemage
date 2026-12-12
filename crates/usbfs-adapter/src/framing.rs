use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DeviceSession, HEADER_BYTES, MAX_IN_FLIGHT_BYTES};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    os::unix::net::UnixStream,
};

pub(crate) fn number(frame: &[u8], offset: usize) -> Result<u32> {
    let word = frame
        .get(offset..)
        .and_then(|tail| tail.first_chunk::<4>())
        .ok_or_else(|| anyhow::anyhow!("missing USB/IP frame field"))?;
    Ok(u32::from_be_bytes(*word))
}
pub(crate) fn set(frame: &mut [u8], offset: usize, value: u32) {
    frame[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}
pub(crate) fn response(command: u32, sequence: u32, status: i32) -> Vec<u8> {
    let mut bytes = vec![0; HEADER_BYTES];
    set(&mut bytes, 0, command);
    set(&mut bytes, 4, sequence);
    set(&mut bytes, 20, status as u32);
    bytes
}

pub(crate) struct Reader {
    bytes: Vec<u8>,
    offset: usize,
}
impl Default for Reader {
    fn default() -> Self {
        Self {
            bytes: vec![0; HEADER_BYTES],
            offset: 0,
        }
    }
}
impl Reader {
    pub fn read(
        &mut self,
        socket: &mut UnixStream,
        session: &DeviceSession,
    ) -> Result<Option<Vec<u8>>> {
        loop {
            match socket.read(&mut self.bytes[self.offset..]) {
                Ok(0) => anyhow::bail!("USBFS wire closed"),
                Ok(count) => self.offset += count,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) => return Err(error.into()),
            }
            if self.offset < self.bytes.len() {
                continue;
            }
            if self.bytes.len() == HEADER_BYTES {
                let length = session.inspect_guest_header(&self.bytes)?;
                if length > self.bytes.len() {
                    self.bytes.resize(length, 0);
                    continue;
                }
            }
            let bytes = std::mem::replace(&mut self.bytes, vec![0; HEADER_BYTES]);
            self.offset = 0;
            return Ok(Some(bytes));
        }
    }
}

#[derive(Default)]
pub(crate) struct Writer {
    queue: VecDeque<Vec<u8>>,
    offset: usize,
    bytes: usize,
}
impl Writer {
    pub fn push(&mut self, frame: Vec<u8>) -> Result<()> {
        ensure!(
            self.queue.len() < 256 && self.bytes + frame.len() <= MAX_IN_FLIGHT_BYTES + 65536,
            "USBFS completion queue saturated"
        );
        self.bytes += frame.len();
        self.queue.push_back(frame);
        Ok(())
    }
    pub fn is_pending(&self) -> bool {
        !self.queue.is_empty()
    }
    pub fn write(&mut self, socket: &mut UnixStream) -> Result<()> {
        while let Some(front) = self.queue.front() {
            match socket.write(&front[self.offset..]) {
                Ok(0) => anyhow::bail!("USBFS wire closed during completion"),
                Ok(count) => {
                    self.offset += count;
                    self.bytes -= count;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error.into()),
            }
            if self.offset == front.len() {
                self.queue.pop_front();
                self.offset = 0;
            }
        }
        Ok(())
    }
}
