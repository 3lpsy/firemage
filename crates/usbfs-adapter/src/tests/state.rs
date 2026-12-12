use crate::{
    abi::Device,
    framing::{Reader, Writer, set},
    observation::UsbfsLayout,
};
use firemage_usbip_protocol::{DescriptorLayout, DeviceSession};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::net::UnixStream,
};

fn layout() -> DescriptorLayout {
    DescriptorLayout::parse(&[
        18, 1, 0, 2, 0, 0, 0, 64, 0x34, 0x12, 0x78, 0x56, 0, 1, 0, 0, 0, 1, 9, 2, 25, 0, 1, 1, 0,
        0x80, 50, 9, 4, 0, 0, 1, 0xff, 0, 0, 0, 7, 5, 0x81, 1, 64, 0, 2,
    ])
    .unwrap()
}
#[test]
fn cached_iso_interval_must_match_kernel_endpoint_and_have_unique_complete_keys() {
    let layout = layout();
    let mut cached = UsbfsLayout {
        observed: layout.expected_layout(1, &[]).unwrap(),
        intervals: vec![(0x81, 2)],
        speed: 3,
    };
    assert!(crate::periodic::intervals(&layout, &cached).is_ok());
    cached.intervals[0].1 = 1;
    assert!(crate::periodic::intervals(&layout, &cached).is_err());
    cached.intervals.clear();
    assert!(crate::periodic::intervals(&layout, &cached).is_err());
    cached.intervals = vec![(0x81, 2), (0x81, 2)];
    assert!(crate::periodic::intervals(&layout, &cached).is_err());
}
#[test]
fn clear_halt_failure_is_a_transfer_error_but_layout_failure_closes() {
    let device = Device(Some(File::open("/dev/null").unwrap().into()));
    let layout = layout();
    let observed = layout.expected_layout(0, &[]).unwrap();
    let mut request = vec![0; 48];
    request[40..48].copy_from_slice(&[2, 1, 0, 0, 0x81, 0, 0, 0]);
    assert_eq!(
        crate::control::special(&device, &layout, &observed, &request).unwrap(),
        Some(-libc::ENOTTY)
    );
    request[40..48].copy_from_slice(&[0, 9, 1, 0, 0, 0, 0, 0]);
    assert!(crate::control::special(&device, &layout, &observed, &request).is_err());
}
#[test]
fn writer_saturation_is_bounded_and_drain_restores_capacity() {
    let mut writer = Writer::default();
    for _ in 0..256 {
        writer.push(vec![7; 48]).unwrap();
    }
    assert!(writer.push(vec![7; 48]).is_err());
    let (mut first, mut second) = UnixStream::pair().unwrap();
    first.set_nonblocking(true).unwrap();
    writer.write(&mut first).unwrap();
    let mut bytes = vec![0; 48 * 256];
    second.read_exact(&mut bytes).unwrap();
    assert!(bytes.iter().all(|byte| *byte == 7));
    assert!(!writer.is_pending());
    writer.push(vec![8; 48]).unwrap();
}
#[test]
fn fragmented_and_coalesced_headers_do_not_commit_parser_state() {
    let layout = layout();
    let observed = layout.expected_layout(0, &[]).unwrap();
    let session = DeviceSession::new(0x10001, layout, &observed).unwrap();
    let mut frame = vec![0; 48];
    for (offset, value) in [(0, 1), (4, 1), (8, 0x10001), (12, 1), (24, 4)] {
        set(&mut frame, offset, value);
    }
    frame[40..48].copy_from_slice(&[0x80, 6, 0, 1, 0, 0, 4, 0]);
    let (mut reader, mut writer) = UnixStream::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let mut framing = Reader::default();
    writer.write_all(&frame[..17]).unwrap();
    assert!(framing.read(&mut reader, &session).unwrap().is_none());
    writer.write_all(&frame[17..]).unwrap();
    writer.write_all(&frame).unwrap();
    assert_eq!(framing.read(&mut reader, &session).unwrap().unwrap(), frame);
    assert_eq!(framing.read(&mut reader, &session).unwrap().unwrap(), frame);
    assert_eq!(session.usage().pending_submits, 0);
}
