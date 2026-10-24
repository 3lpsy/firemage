use crate::validate::invalid;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

pub const MAX_FRAME_BYTES: usize = 65_536;
pub const MAX_DATA_BYTES: usize = 16_384;

pub fn encode_data(data: &[u8]) -> String {
    STANDARD.encode(data)
}

pub fn decode_data(data: &str) -> io::Result<Vec<u8>> {
    if data.len() > MAX_DATA_BYTES.div_ceil(3) * 4 {
        return Err(invalid("terminal input too large"));
    }
    let decoded = STANDARD
        .decode(data)
        .map_err(|_| invalid("invalid terminal input encoding"))?;
    if decoded.len() > MAX_DATA_BYTES {
        return Err(invalid("terminal input too large"));
    }
    Ok(decoded)
}

pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> io::Result<T> {
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 || size > MAX_FRAME_BYTES {
        return Err(invalid("invalid guest frame length"));
    }
    let mut data = vec![0; size];
    reader.read_exact(&mut data)?;
    serde_json::from_slice(&data).map_err(|_| invalid("invalid guest frame"))
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, message: &T) -> io::Result<()> {
    let data = serde_json::to_vec(message).map_err(io::Error::other)?;
    if data.is_empty() || data.len() > MAX_FRAME_BYTES {
        return Err(invalid("invalid guest frame length"));
    }
    writer.write_all(&(data.len() as u32).to_be_bytes())?;
    writer.write_all(&data)
}

/// Collects a non-blocking stream's bytes and yields whole frames of at most `max` bytes.
#[derive(Debug)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    max: usize,
}

impl FrameDecoder {
    pub fn new(max: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next whole frame, `None` until one is complete; a bad length or body is an error.
    pub fn take_frame<T: DeserializeOwned>(&mut self) -> io::Result<Option<T>> {
        let Some(header) = self.buffer.first_chunk::<4>() else {
            return Ok(None);
        };
        let size = u32::from_be_bytes(*header) as usize;
        if size == 0 || size > self.max {
            return Err(invalid("invalid guest frame length"));
        }
        if self.buffer.len() < size + 4 {
            return Ok(None);
        }
        let frame = serde_json::from_slice(&self.buffer[4..size + 4]);
        self.buffer.drain(..size + 4);
        frame.map(Some).map_err(|_| invalid("invalid guest frame"))
    }
}
