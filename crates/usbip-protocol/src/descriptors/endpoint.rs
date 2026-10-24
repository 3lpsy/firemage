use anyhow::{Result, ensure};

use super::{EndpointDescriptor, TransferType};

pub(super) fn parse(bytes: &[u8]) -> Result<EndpointDescriptor> {
    ensure!(
        bytes.len() == 7 || bytes.len() == 9,
        "invalid USB endpoint descriptor"
    );
    ensure!(
        bytes[2] & 0x70 == 0 && bytes[2] & 0x0f != 0,
        "invalid USB endpoint address"
    );
    let transfer_type = match bytes[3] & 3 {
        0 => TransferType::Control,
        1 => TransferType::Isochronous,
        2 => TransferType::Bulk,
        _ => TransferType::Interrupt,
    };
    let packet = u16::from_le_bytes([bytes[4], bytes[5]]);
    ensure!(
        packet & 0xe000 == 0 && packet & 0x7ff <= 1024,
        "invalid USB maximum packet size"
    );
    Ok(EndpointDescriptor {
        address: if transfer_type == TransferType::Control {
            bytes[2] & 0x0f
        } else {
            bytes[2]
        },
        transfer_type,
        max_packet_size: packet,
        interval: bytes[6],
        max_streams: 0,
    })
}

pub(super) fn companion(endpoint: &mut EndpointDescriptor, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() == 6 && bytes[2] <= 15,
        "invalid USB SuperSpeed companion"
    );
    if endpoint.transfer_type == TransferType::Bulk {
        ensure!(bytes[3] <= 16, "invalid USB bulk stream count");
        endpoint.max_streams = bytes[3];
    }
    Ok(())
}
