use crate::{
    abi::{IsoPacket, IsoUrb, Storage, Urb},
    framing::{number, response, set},
    transfer::Transfer,
};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::TransferType;

pub(crate) struct Group {
    pub parts: Vec<Transfer>,
    pub sequence: u32,
    pub remaining: usize,
    pub submitted: Vec<bool>,
    pub failure: Option<i32>,
    pub unlink: Option<u32>,
    pub requested: usize,
    direction: u32,
    start_frame: u32,
    packets: Vec<(u32, u32)>,
    iso: bool,
}

impl Group {
    // Caller already validated the full wire frame; every allocation has a bounded, stable address.
    pub fn new(frame: &[u8], kind: TransferType, interval: u32) -> Result<Self> {
        let direction = number(frame, 12)?;
        let requested = number(frame, 24)? as usize;
        let mut group = Self {
            parts: Vec::new(),
            sequence: number(frame, 4)?,
            remaining: 0,
            submitted: Vec::new(),
            failure: None,
            unlink: None,
            requested,
            direction,
            start_frame: number(frame, 28)?,
            packets: Vec::new(),
            iso: kind == TransferType::Isochronous,
        };
        if !group.iso {
            group.parts.push(Transfer::new(frame, kind)?);
        } else {
            let descriptors = &frame[48 + if direction == 0 { requested } else { 0 }..];
            for packet in descriptors.as_chunks::<16>().0 {
                group.packets.push((number(packet, 0)?, number(packet, 4)?));
            }
            if group.packets.is_empty()
                || interval == 0
                || group.packets.iter().any(|(_, length)| *length > 98304)
            {
                group.failure = Some(-libc::EINVAL);
            } else if number(frame, 36)? != interval {
                group.failure = Some(-libc::EOPNOTSUPP);
            } else {
                for (chunk, packets) in group.packets.chunks(128).enumerate() {
                    group
                        .parts
                        .push(iso_part(frame, packets, chunk * 128, interval)?);
                }
            }
        }
        group.submitted.resize(group.parts.len(), false);
        Ok(group)
    }

    pub fn fail_unsubmitted(&mut self, from: usize, status: i32) {
        self.failure = Some(status);
        for part in &mut self.parts[from..] {
            part.urb.status = status;
            for packet in part.urb.packets_mut() {
                packet.status = status;
            }
        }
    }

    pub fn complete(&self) -> Result<Vec<u8>> {
        ensure!(self.remaining == 0, "USBFS group still owns submitted URBs");
        if let Some(sequence) = self.unlink {
            return Ok(response(4, sequence, -libc::ECONNRESET));
        }
        if !self.iso {
            return self.parts[0].complete();
        }
        let mut actual = 0;
        let mut errors = 0;
        let mut status = self.failure.unwrap_or(0);
        let mut payload = Vec::new();
        let mut descriptors = Vec::with_capacity(self.packets.len() * 16);
        let mut index = 0;
        for part in &self.parts {
            if status == 0 && part.urb.status != 0 {
                status = part.urb.status;
            }
            let mut position = 0;
            let mut part_actual = 0;
            for packet in part.urb.packets() {
                let (offset, length) = self.packets[index];
                ensure!(
                    packet.length == length && packet.actual_length <= length,
                    "invalid USBFS ISO packet completion"
                );
                if self.direction == 1 {
                    payload.extend_from_slice(
                        &part.buffer[position..position + packet.actual_length as usize],
                    );
                }
                position += length as usize;
                part_actual += packet.actual_length;
                errors += u32::from(packet.status != 0);
                for field in [offset, length, packet.actual_length, packet.status as u32] {
                    descriptors.extend_from_slice(&field.to_be_bytes());
                }
                index += 1;
            }
            ensure!(
                part.urb.actual_length >= 0 && part.urb.actual_length as u32 == part_actual,
                "USBFS ISO actual length differs from packet sum"
            );
            actual += part_actual;
        }
        // Invalid ISO parameters get one complete errno reply with the original packet layout intact.
        if self.parts.is_empty() {
            for &(offset, length) in &self.packets {
                for value in [offset, length, 0, status as u32] {
                    descriptors.extend_from_slice(&value.to_be_bytes());
                }
            }
            errors = self.packets.len() as u32;
        }
        let mut reply = response(3, self.sequence, status);
        set(&mut reply, 24, actual);
        set(&mut reply, 28, self.start_frame);
        set(&mut reply, 32, self.packets.len() as u32);
        set(&mut reply, 36, errors);
        reply.extend(payload);
        reply.extend(descriptors);
        Ok(reply)
    }
}

fn iso_part(frame: &[u8], packets: &[(u32, u32)], first: usize, interval: u32) -> Result<Transfer> {
    let incoming = number(frame, 12)? == 1;
    let mut buffer = vec![0; packets.iter().map(|(_, length)| *length as usize).sum()];
    let mut position = 0;
    let mut native = [IsoPacket::default(); 128];
    for (index, &(offset, length)) in packets.iter().enumerate() {
        if !incoming {
            buffer[position..position + length as usize].copy_from_slice(
                &frame[48 + offset as usize..48 + offset as usize + length as usize],
            );
        }
        position += length as usize;
        native[index].length = length;
    }
    // USBFS does not report HCD-adjusted frames; preserve the requested frame and ASAP flag only.
    let header = Urb {
        kind: 0,
        endpoint: number(frame, 16)? as u8 | if incoming { 0x80 } else { 0 },
        flags: number(frame, 20)? & (1 | 2 | 0x80),
        buffer: buffer.as_mut_ptr(),
        buffer_length: buffer.len() as i32,
        start_frame: number(frame, 28)?.wrapping_add((first as u32).wrapping_mul(interval)) as i32,
        packets: packets.len() as i32,
        ..Urb::default()
    };
    Ok(Transfer {
        sequence: number(frame, 4)?,
        urb: Storage::Iso(Box::new(IsoUrb {
            header,
            packets: native,
        })),
        buffer,
        direction: u32::from(incoming),
        setup_bytes: 0,
        unlink: None,
    })
}
