use super::{attach::is_attached, capability::GuestUsb, framing::handshake};
use firemage_guest_control_protocol::*;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

#[tokio::test]
async fn acknowledgement_leaves_coalesced_usb_frames_unread_and_rejects_bad_headers() {
    for (version, oversized) in [
        (USB_VERSION, false),
        (USB_VERSION + 1, false),
        (USB_VERSION, true),
    ] {
        let (mut host, mut guest) = tokio::net::UnixStream::pair().unwrap();
        let hello = UsbDataHello {
            version: USB_VERSION,
            attachment: Uuid::new_v4(),
            generation: 7,
            token: "ab".repeat(32).try_into().unwrap(),
        };
        let producer = tokio::spawn(async move {
            let length = guest.read_u32().await.unwrap() as usize;
            let mut request = vec![0; length];
            guest.read_exact(&mut request).await.unwrap();
            let decoded: UsbDataHello = decode(&request).unwrap();
            decoded.ensure_valid().unwrap();
            if oversized {
                guest.write_u32(MAX_FRAME_BYTES as u32 + 1).await.unwrap();
                return;
            }
            let ack = encode(&UsbDataReady { version }).unwrap();
            let mut frame = (ack.len() as u32).to_be_bytes().to_vec();
            frame.extend(ack);
            frame.extend(b"usbip");
            guest.write_all(&frame).await.unwrap();
        });
        let result = handshake(&mut host, &hello).await;
        if version == USB_VERSION && !oversized {
            result.unwrap();
            let mut bytes = [0; 5];
            host.read_exact(&mut bytes).await.unwrap();
            assert_eq!(&bytes, b"usbip");
        } else {
            assert!(result.is_err());
        }
        producer.await.unwrap();
    }
}

#[test]
fn guest_attachment_requires_exact_live_generation_and_completed_handoff() {
    let attachment = Uuid::new_v4();
    let mut status = UsbStatus {
        version: USB_VERSION,
        available: true,
        reason: None,
        max_devices: 16,
        attachments: vec![UsbAttachmentStatus {
            attachment,
            generation: 9,
            port: 3,
            state: UsbAttachmentState::Prepared,
            error: None,
        }],
    };
    assert!(!is_attached(&status, attachment, 9).unwrap());
    assert!(is_attached(&status, attachment, 8).is_err());
    assert!(is_attached(&status, Uuid::new_v4(), 9).is_err());
    status.attachments[0].state = UsbAttachmentState::Attached;
    assert!(is_attached(&status, attachment, 9).unwrap());
    status.available = false;
    assert!(is_attached(&status, attachment, 9).is_err());
    status.available = true;
    status.attachments[0].state = UsbAttachmentState::Failed;
    assert!(is_attached(&status, attachment, 9).is_err());
}

#[test]
fn capability_cache_cannot_reuse_a_pid_from_another_boot() {
    let cache = GuestUsb::default();
    let mut row = firemage_orm::vms::Model {
        id: Uuid::new_v4().to_string(),
        owner_id: "owner".into(),
        name: "vm".into(),
        spec: "{}".into(),
        state: "running".into(),
        error: None,
        socket: "/unused".into(),
        pid: Some(42),
        process_start: Some("boot:1".into()),
    };
    let first = cache.cell(&row).unwrap();
    assert!(Arc::ptr_eq(&first, &cache.cell(&row).unwrap()));
    row.process_start = Some("boot:2".into());
    let second = cache.cell(&row).unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    row.pid = Some(43);
    assert!(!Arc::ptr_eq(&second, &cache.cell(&row).unwrap()));
}
