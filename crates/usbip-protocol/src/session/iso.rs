use anyhow::{Result, ensure};

use super::state::{IsoPacket, Pending};
use crate::{ISO_DESCRIPTOR_BYTES, TransferType};

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("fixed ISO field"),
    )
}

// Keep original packet placement: compact IN replies must not choose new guest-buffer offsets.
pub(super) fn submit(bytes: &[u8], requested: usize, direction: u32) -> Result<Vec<IsoPacket>> {
    ensure!(
        bytes.len().is_multiple_of(ISO_DESCRIPTOR_BYTES),
        "truncated USB ISO descriptors"
    );
    let mut result = Vec::with_capacity(bytes.len() / ISO_DESCRIPTOR_BYTES);
    let mut previous_end = 0;
    for packet in bytes.as_chunks::<ISO_DESCRIPTOR_BYTES>().0 {
        let offset = word(packet, 0) as usize;
        let length = word(packet, 4) as usize;
        ensure!(
            offset <= requested && length <= requested - offset,
            "USB ISO packet exceeds transfer buffer"
        );
        ensure!(
            offset >= previous_end,
            "overlapping or unordered USB ISO packets"
        );
        // Linux's compact IN unpacker moves packets after the first and leaves packet zero at offset zero.
        ensure!(
            direction == 0 || !result.is_empty() || offset == 0,
            "USB ISO IN first packet must start at zero"
        );
        ensure!(
            word(packet, 8) == 0,
            "submitted USB ISO packet has completed bytes"
        );
        ensure!(
            (-4095..=0).contains(&(word(packet, 12) as i32)),
            "invalid USB ISO packet status"
        );
        previous_end = offset + length;
        result.push(IsoPacket { offset, length });
    }
    Ok(result)
}

pub(super) fn complete(bytes: &[u8], pending: &Pending, actual: usize) -> Result<()> {
    ensure!(
        bytes.len() == pending.packets.len() * ISO_DESCRIPTOR_BYTES,
        "USB ISO completion count mismatch"
    );
    let mut total = 0;
    for (packet, original) in bytes
        .as_chunks::<ISO_DESCRIPTOR_BYTES>()
        .0
        .iter()
        .zip(&pending.packets)
    {
        let offset = word(packet, 0) as usize;
        let length = word(packet, 4) as usize;
        let completed = word(packet, 8) as usize;
        ensure!(
            offset == original.offset && length == original.length,
            "USB ISO completion changed packet layout"
        );
        ensure!(
            completed <= length,
            "USB ISO completion exceeds packet length"
        );
        ensure!(
            (-4095..=0).contains(&(word(packet, 12) as i32)),
            "invalid USB ISO completion status"
        );
        total += completed;
        ensure!(
            total <= pending.requested,
            "USB ISO completion exceeds transfer buffer"
        );
    }
    if pending.transfer_type == TransferType::Isochronous {
        ensure!(total == actual, "USB ISO completion byte count mismatch");
    }
    Ok(())
}
