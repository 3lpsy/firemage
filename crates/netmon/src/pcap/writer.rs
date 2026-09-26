//! Classic little-endian pcap framing (magic 0xa1b2c3d4, v2.4, Ethernet).
use std::io::{self, Write};

pub const GLOBAL_HEADER_LEN: usize = 24;
pub const RECORD_HEADER_LEN: usize = 16;
const MAGIC: u32 = 0xa1b2c3d4;
const LINKTYPE_ETHERNET: u32 = 1;

pub fn global_header(snaplen: u32) -> [u8; GLOBAL_HEADER_LEN] {
    let mut out = [0u8; GLOBAL_HEADER_LEN];
    out[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    out[4..6].copy_from_slice(&2u16.to_le_bytes());
    out[6..8].copy_from_slice(&4u16.to_le_bytes());
    out[16..20].copy_from_slice(&snaplen.to_le_bytes());
    out[20..24].copy_from_slice(&LINKTYPE_ETHERNET.to_le_bytes());
    out
}

pub fn record_header(ts_us: i64, incl_len: u32, orig_len: u32) -> [u8; RECORD_HEADER_LEN] {
    let mut out = [0u8; RECORD_HEADER_LEN];
    out[0..4].copy_from_slice(&(ts_us.div_euclid(1_000_000) as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(ts_us.rem_euclid(1_000_000) as u32).to_le_bytes());
    out[8..12].copy_from_slice(&incl_len.to_le_bytes());
    out[12..16].copy_from_slice(&orig_len.to_le_bytes());
    out
}

/// Writes one record truncated to `snaplen`; returns the bytes written.
pub fn write_record<W: Write>(
    w: &mut W,
    ts_us: i64,
    snaplen: u32,
    frame: &[u8],
    wire_len: u32,
) -> io::Result<usize> {
    let incl = frame.len().min(snaplen as usize);
    w.write_all(&record_header(
        ts_us,
        incl as u32,
        wire_len.max(incl as u32),
    ))?;
    w.write_all(&frame[..incl])?;
    Ok(RECORD_HEADER_LEN + incl)
}

pub fn record_len(frame_len: usize, snaplen: u32) -> u64 {
    (RECORD_HEADER_LEN + frame_len.min(snaplen as usize)) as u64
}
