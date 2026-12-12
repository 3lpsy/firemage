use crate::{
    abi::{self, Device},
    framing::{number, response},
    group::Group,
};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{MAX_IN_FLIGHT_BYTES, MAX_PENDING, TransferType};
use std::{collections::BTreeMap, io};

pub(crate) trait UrbIo {
    fn submit(&self, pointer: *mut libc::c_void) -> io::Result<()>;
    fn discard(&self, pointer: *mut libc::c_void) -> io::Result<()>;
}
impl UrbIo for Device {
    fn submit(&self, pointer: *mut libc::c_void) -> io::Result<()> {
        self.ioctl(abi::SUBMIT, pointer)
    }
    fn discard(&self, pointer: *mut libc::c_void) -> io::Result<()> {
        self.ioctl(abi::DISCARD, pointer)
    }
}

#[derive(Default)]
pub(crate) struct Transactions {
    groups: BTreeMap<u32, Group>,
    pointers: BTreeMap<usize, (u32, usize)>,
    bytes: usize,
}
impl Transactions {
    pub fn submit(
        &mut self,
        device: &impl UrbIo,
        frame: &[u8],
        kind: TransferType,
        interval: u32,
    ) -> Result<Option<Vec<u8>>> {
        let sequence = number(frame, 4)?;
        let bytes = number(frame, 24)? as usize;
        ensure!(
            !self.groups.contains_key(&sequence)
                && self.groups.len() < MAX_PENDING
                && bytes <= MAX_IN_FLIGHT_BYTES - self.bytes,
            "USBFS pending transfer bound exceeded"
        );
        if kind == TransferType::Interrupt {
            let error = if interval == 0 {
                Some(libc::EINVAL)
            } else if number(frame, 36)? != interval {
                Some(libc::EOPNOTSUPP)
            } else {
                None
            };
            if let Some(error) = error {
                return Ok(Some(response(3, sequence, -error)));
            }
        }
        let group = self
            .groups
            .entry(sequence)
            .or_insert(Group::new(frame, kind, interval)?);
        self.bytes += bytes;
        for index in 0..group.parts.len() {
            let pointer = group.parts[index].pointer();
            ensure!(
                !self.pointers.contains_key(&(pointer as usize)),
                "USBFS reused live URB address"
            );
            match device.submit(pointer) {
                Ok(()) => {
                    self.pointers.insert(pointer as usize, (sequence, index));
                    group.submitted[index] = true;
                    group.remaining += 1;
                }
                Err(error) => {
                    group.fail_unsubmitted(index, -error.raw_os_error().unwrap_or(libc::EIO));
                    cancel(device, group)?;
                    break;
                }
            }
        }
        self.finish(sequence)
    }

    pub fn unlink(
        &mut self,
        device: &impl UrbIo,
        sequence: u32,
        target: u32,
    ) -> Result<Option<Vec<u8>>> {
        let group = self
            .groups
            .get_mut(&target)
            .ok_or_else(|| anyhow::anyhow!("USBFS unlink target disappeared"))?;
        ensure!(group.unlink.is_none(), "USBFS duplicate forwarded unlink");
        group.unlink = Some(sequence);
        cancel(device, group)?;
        self.finish(target)
    }

    pub fn reap(&mut self, pointer: usize) -> Result<Option<Vec<u8>>> {
        let (sequence, index) = self
            .pointers
            .remove(&pointer)
            .ok_or_else(|| anyhow::anyhow!("USBFS returned unknown URB pointer"))?;
        let group = self
            .groups
            .get_mut(&sequence)
            .ok_or_else(|| anyhow::anyhow!("USBFS completion group missing"))?;
        ensure!(
            group.submitted[index] && group.remaining > 0,
            "USBFS duplicate child completion"
        );
        group.submitted[index] = false;
        group.remaining -= 1;
        self.finish(sequence)
    }

    fn finish(&mut self, sequence: u32) -> Result<Option<Vec<u8>>> {
        let std::collections::btree_map::Entry::Occupied(group) = self.groups.entry(sequence)
        else {
            anyhow::bail!("USBFS transfer group missing");
        };
        if group.get().remaining != 0 {
            return Ok(None);
        }
        let group = group.remove();
        self.bytes -= group.requested;
        Ok(Some(group.complete()?))
    }
}

fn cancel(device: &impl UrbIo, group: &mut Group) -> Result<()> {
    for (index, part) in group.parts.iter_mut().enumerate() {
        if group.submitted[index]
            && let Err(error) = device.discard(part.pointer())
        {
            ensure!(
                matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOENT)),
                "USBFS discard failed: {error}"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
