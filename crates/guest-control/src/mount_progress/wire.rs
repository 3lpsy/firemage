use firemage_mount_types::{MAX_PUBLIC_MOUNT_STATUS_BYTES, VmMountStatus};
use std::io::{self, Read, Write};

const QUERY: &[u8] = br#"{"version":1,"command":"status"}"#;
const MAX_QUERY_BYTES: usize = 128;

pub(super) fn query(stream: &mut (impl Read + Write)) -> io::Result<VmMountStatus> {
    write_bytes(stream, QUERY)?;
    let bytes = read_bytes(stream, MAX_PUBLIC_MOUNT_STATUS_BYTES - 4)?;
    let status: VmMountStatus = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    status.ensure_valid().map_err(io::Error::other)?;
    Ok(status)
}

pub(super) fn read_query(reader: &mut impl Read) -> io::Result<()> {
    let bytes = read_bytes(reader, MAX_QUERY_BYTES)?;
    let request: serde_json::Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if request != serde_json::json!({"version": 1, "command": "status"}) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported mount status request",
        ));
    }
    Ok(())
}

pub(super) fn write_bytes(writer: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() + 4 > MAX_PUBLIC_MOUNT_STATUS_BYTES {
        return Err(io::Error::other("mount status exceeds public reply limit"));
    }
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(bytes)
}

fn read_bytes(reader: &mut impl Read, maximum: usize) -> io::Result<Vec<u8>> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length > maximum {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "mount status frame exceeds limit",
        ));
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}
