use anyhow::{Result, ensure};

use crate::{HEADER_BYTES, MAX_FRAME_BYTES};

pub(crate) const SUBMIT: u32 = 1;
pub(crate) const UNLINK: u32 = 2;
pub(crate) const RET_SUBMIT: u32 = 3;
pub(crate) const RET_UNLINK: u32 = 4;

pub(crate) struct Header<'a>(&'a [u8; HEADER_BYTES]);

impl<'a> Header<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self> {
        let bytes = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("expected a 48-byte USB/IP header"))?;
        Ok(Self(bytes))
    }

    pub(crate) fn word(&self, offset: usize) -> u32 {
        u32::from_be_bytes(
            self.0[offset..offset + 4]
                .try_into()
                .expect("fixed header field"),
        )
    }

    pub(crate) fn signed(&self, offset: usize) -> i32 {
        self.word(offset) as i32
    }

    pub(crate) fn command(&self) -> u32 {
        self.word(0)
    }
    pub(crate) fn sequence(&self) -> u32 {
        self.word(4)
    }
    pub(crate) fn device(&self) -> u32 {
        self.word(8)
    }
    pub(crate) fn direction(&self) -> u32 {
        self.word(12)
    }
    pub(crate) fn endpoint(&self) -> u32 {
        self.word(16)
    }
    pub(crate) fn setup(&self) -> &[u8] {
        &self.0[40..48]
    }

    pub(crate) fn ensure_zero(&self, offset: usize) -> Result<()> {
        ensure!(
            self.0[offset..].iter().all(|byte| *byte == 0),
            "nonzero USB/IP reserved bytes"
        );
        Ok(())
    }

    pub(crate) fn bounded(&self, offset: usize, maximum: usize) -> Result<usize> {
        let value = self.signed(offset);
        ensure!(
            value >= 0 && value as usize <= maximum,
            "USB/IP length or count exceeds limit"
        );
        Ok(value as usize)
    }

    pub(crate) fn ensure_status(&self, offset: usize) -> Result<()> {
        ensure!(
            (-4095..=0).contains(&self.signed(offset)),
            "invalid USB/IP completion status"
        );
        Ok(())
    }
}

pub(crate) fn frame_length(payload: usize, packets: usize) -> Result<usize> {
    let size = packets
        .checked_mul(crate::ISO_DESCRIPTOR_BYTES)
        .and_then(|bytes| bytes.checked_add(payload))
        .and_then(|bytes| bytes.checked_add(HEADER_BYTES))
        .ok_or_else(|| anyhow::anyhow!("USB/IP frame length overflow"))?;
    ensure!(size <= MAX_FRAME_BYTES, "USB/IP frame exceeds limit");
    Ok(size)
}

pub(crate) fn unlink_reply(sequence: u32) -> [u8; HEADER_BYTES] {
    let mut bytes = [0; HEADER_BYTES];
    bytes[..4].copy_from_slice(&RET_UNLINK.to_be_bytes());
    bytes[4..8].copy_from_slice(&sequence.to_be_bytes());
    bytes
}
