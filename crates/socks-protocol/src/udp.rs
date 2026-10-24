use crate::{Address, decode_address};
use anyhow::{Result, ensure};

pub const MAX_DATAGRAM_BYTES: usize = 65507;

/// Fragmentation is unsupported. The returned payload borrows the bounded input datagram.
pub fn decode_datagram(bytes: &[u8]) -> Result<(Address, &[u8])> {
    ensure!(
        bytes.len() <= MAX_DATAGRAM_BYTES,
        "SOCKS5 datagram is too large"
    );
    ensure!(
        bytes.len() >= 3 && bytes[..3] == [0, 0, 0],
        "invalid or fragmented SOCKS5 datagram"
    );
    let (address, length) = decode_address(&bytes[3..])?;
    ensure!(
        address.port() != 0,
        "SOCKS5 UDP requires a destination port"
    );
    Ok((address, &bytes[3 + length..]))
}

pub fn encode_datagram(address: &Address, payload: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        address.port() != 0,
        "SOCKS5 UDP requires a destination port"
    );
    ensure!(
        payload.len() <= MAX_DATAGRAM_BYTES,
        "SOCKS5 datagram is too large"
    );
    let mut bytes = vec![0, 0, 0];
    address.encode(&mut bytes)?;
    ensure!(
        bytes.len() + payload.len() <= MAX_DATAGRAM_BYTES,
        "SOCKS5 datagram is too large"
    );
    bytes.extend(payload);
    Ok(bytes)
}
