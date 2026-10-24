use super::*;
use plist::Value;

#[test]
fn xml_rejects_duplicate_keys_entities_and_excessive_nesting() {
    for value in [
        "<plist version=\"1.0\"><dict><key>MessageType</key><string>Listen</string><key>MessageType</key><string>Connect</string></dict></plist>".to_owned(),
        "<!DOCTYPE plist [<!ENTITY leak SYSTEM 'file:///etc/passwd'>]><plist version=\"1.0\"><string>&leak;</string></plist>".into(),
        format!("<plist version=\"1.0\">{}<string>x</string>{}</plist>", "<array>".repeat(33), "</array>".repeat(33)),
        "<plist version=\"1.0\"><string>&unknown;</string></plist>".into(),
    ] { assert!(plist::parse(value.as_bytes()).is_err()); }
    let secret = Value::Data(vec![0, 1, 255, 40, 0]);
    assert!(plist::parse(&secret.xml()).unwrap() == secret);
}

#[test]
fn strict_typed_requests_rebuild_destination_and_deny_mutation() {
    for name in [
        "SavePairRecord",
        "DeletePairRecord",
        "ListListeners",
        "Anything",
    ] {
        let value = Value::dict([("MessageType", Value::String(name.into()))]);
        assert!(UsbmuxdRequest::parse(&value).is_err());
    }
    let connect = UsbmuxdRequest::Connect {
        device: 51,
        port: 62078,
    };
    assert_eq!(UsbmuxdRequest::parse(&connect.value()).unwrap(), connect);
    let smuggled = Value::dict([
        ("MessageType", Value::String("ListDevices".into())),
        ("DeviceID", Value::Integer(1)),
    ]);
    assert!(UsbmuxdRequest::parse(&smuggled).is_err());
}

#[tokio::test]
async fn invalid_header_lengths_are_rejected_before_body_allocation() {
    for length in [0u32, 15, (MAX_REQUEST + 1) as u32, u32::MAX] {
        let mut bytes = Vec::new();
        for word in [length, 1, 8, 7] {
            bytes.extend(word.to_le_bytes());
        }
        assert!(
            Frame::read(&mut bytes.as_slice(), MAX_REQUEST)
                .await
                .is_err()
        );
    }
    let frame = Frame {
        tag: 9,
        value: UsbmuxdRequest::ListDevices.value(),
    };
    let mut data = Vec::new();
    frame.write(&mut data).await.unwrap();
    let decoded = Frame::read(&mut data.as_slice(), MAX_REQUEST)
        .await
        .unwrap();
    assert_eq!(decoded.tag, 9);
    assert_eq!(
        UsbmuxdRequest::parse(&decoded.value).unwrap(),
        UsbmuxdRequest::ListDevices
    );
}
