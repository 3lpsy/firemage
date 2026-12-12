#[test]
fn invalid_reply_marker_precedes_nested_transport_classification() {
    let error: anyhow::Error = std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into();
    assert!(super::is_startup_transport_error(&error));
    let rejected: anyhow::Error = crate::guest_control::InvalidControlReply::new(error).into();
    assert!(!super::is_startup_transport_error(&rejected));
    assert!(rejected.to_string().contains("unexpected end of file"));
    assert!(!super::is_startup_transport_error(
        &std::io::Error::other("unclassified").into()
    ));
}
