use netlink_packet_core::{NetlinkMessage, NetlinkPayload};
use netlink_packet_netfilter::NetfilterMessage;
use std::{
    io,
    time::{Duration, Instant},
};

/// UNBIND flushes pending packet batches before its ACK; deliver them while awaiting that ACK.
pub(super) fn receive(
    sequence: u32,
    mut recv: impl FnMut(&mut [u8]) -> io::Result<usize>,
    mut packets: impl FnMut(&[u8]),
) -> io::Result<u64> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut dropped = 0;
    let mut buffer = vec![0u8; 64 * 1024];
    for _ in 0..256 {
        if Instant::now() >= deadline {
            break;
        }
        let size = match recv(&mut buffer) {
            Ok(size) => size,
            Err(error) if crate::sockopt::is_timeout(&error) => continue,
            Err(error) if crate::sockopt::is_errno(&error, &[libc::ENOBUFS]) => {
                dropped += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        let bytes = &buffer[..size];
        packets(bytes);
        let mut offset = 0;
        while bytes.len().saturating_sub(offset) >= 16 {
            let message = NetlinkMessage::<NetfilterMessage>::deserialize(&bytes[offset..])
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let length = message.header.length as usize;
            if length < 16 || length > bytes.len() - offset {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if message.header.sequence_number == sequence
                && let NetlinkPayload::Error(error) = message.payload
            {
                return if error.code.is_some() {
                    Err(error.to_io())
                } else {
                    Ok(dropped)
                };
            }
            offset += (length + 3) & !3;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "nflog acknowledgement was not received",
    ))
}
