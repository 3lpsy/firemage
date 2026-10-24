use crate::wire::Reader;
use anyhow::{Result, ensure};

pub(crate) fn host_bound(packet: &[u8]) -> Result<bool> {
    let mut reader = Reader(packet);
    ensure!(reader.byte()? == 7, "expected SSH extension information");
    let count = reader.uint()? as usize;
    ensure!(count <= reader.0.len() / 8, "invalid SSH extension count");
    let mut versions = 0;
    let mut supported = false;
    for _ in 0..count {
        let name = reader.string()?;
        ensure!(
            !name.is_empty() && name.iter().all(|b| (33..=126).contains(b) && *b != b','),
            "invalid SSH extension name"
        );
        let value = reader.string()?;
        if name == b"publickey-hostbound@openssh.com" {
            versions += 1;
            supported = value == b"0";
        }
    }
    reader.end()?;
    Ok(versions == 1 && supported)
}
