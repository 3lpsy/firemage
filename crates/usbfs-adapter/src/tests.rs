use crate::{
    abi::Urb,
    framing::{number, set},
    transfer::Transfer,
};
use firemage_usbip_protocol::TransferType;

#[test]
fn native_usbfs_abi_matches_linux_64_bit() {
    assert_eq!(size_of::<Urb>(), 56);
    assert_eq!(std::mem::offset_of!(Urb, buffer), 16);
    assert_eq!(std::mem::offset_of!(Urb, context), 48);
    assert_eq!(
        crate::abi::SUBMIT,
        0x8000_0000 | (size_of::<Urb>() as u64) << 16 | 0x550a
    );
}
fn request(kind: TransferType, direction: u32) -> Vec<u8> {
    let mut frame = vec![0; 48 + if direction == 0 { 4 } else { 0 }];
    set(&mut frame, 4, 7);
    set(&mut frame, 12, direction);
    set(&mut frame, 24, 4);
    set(
        &mut frame,
        16,
        if kind == TransferType::Control { 0 } else { 1 },
    );
    frame[40..48].copy_from_slice(&[0x80, 6, 0, 1, 0, 0, 4, 0]);
    if direction == 0 {
        frame[48..].copy_from_slice(b"data");
    }
    frame
}
#[test]
fn control_setup_not_counted_in_completion_bytes() {
    let mut transfer =
        Transfer::new(&request(TransferType::Control, 1), TransferType::Control).unwrap();
    assert_eq!(transfer.urb.buffer_length, 12);
    transfer.buffer[8..].copy_from_slice(b"data");
    transfer.urb.actual_length = 4;
    let reply = transfer.complete().unwrap();
    assert_eq!(number(&reply, 24).unwrap(), 4);
    assert_eq!(&reply[48..], b"data");
}
#[test]
fn cancelled_transfer_yields_only_unlink_and_keeps_allocation() {
    let mut transfer = Transfer::new(
        &request(TransferType::Interrupt, 1),
        TransferType::Interrupt,
    )
    .unwrap();
    let pointer = transfer.pointer();
    transfer.unlink = Some(9);
    assert_eq!(transfer.pointer(), pointer);
    let reply = transfer.complete().unwrap();
    assert_eq!(number(&reply, 0).unwrap(), 4);
    assert_eq!(number(&reply, 4).unwrap(), 9);
    assert_eq!(number(&reply, 20).unwrap() as i32, -libc::ECONNRESET);
    assert_eq!(reply.len(), 48);
}
#[test]
fn output_completion_has_no_payload_and_rejects_invalid_length() {
    let mut transfer = Transfer::new(&request(TransferType::Bulk, 0), TransferType::Bulk).unwrap();
    assert_eq!(transfer.buffer, b"data");
    transfer.urb.actual_length = 4;
    assert_eq!(transfer.complete().unwrap().len(), 48);
    transfer.urb.actual_length = 5;
    assert!(transfer.complete().is_err());
}

mod state;
