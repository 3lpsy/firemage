use super::*;
#[test]
fn commands_are_bounded_framed_and_strict() {
    assert!(line(&mut std::io::Cursor::new(vec![b'x'; 65537])).is_err());
    assert!(line(&mut std::io::Cursor::new(b"{}".to_vec())).is_err());
    assert!(
        line(&mut std::io::Cursor::new(Vec::new()))
            .unwrap()
            .is_none()
    );
    let valid = br#"{"id":"one","command":"status"}"#;
    assert!(crate::command::Request::parse(valid).is_ok());
    assert!(
        crate::command::Request::parse(br#"{"id":"one","command":"status","extra":1}"#).is_err()
    );
    assert!(
        crate::command::Request::parse(br#"{"id":"one","id":"two","command":"status"}"#).is_err()
    );
    assert!(crate::command::duration(0).is_err());
    assert!(crate::command::duration(u64::MAX).is_err());
}
