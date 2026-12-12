use super::combined;

#[test]
fn successful_raw_reconciliation_preserves_disconnected_service_status() {
    assert_eq!(
        combined(Ok(Some("Service device disconnected")), Ok(()), Ok(())).as_deref(),
        Some("Service device disconnected")
    );
    assert!(combined(Ok(None), Ok(()), Ok(())).is_none());
    let mixed = combined(
        Ok(Some("Service device disconnected")),
        Ok(()),
        Err(anyhow::anyhow!("USB is held")),
    )
    .unwrap();
    assert!(mixed.contains("Service device disconnected") && mixed.contains("USB is held"));
}

#[test]
fn status_bounds_utf8_bytes_and_strips_guest_control_characters() {
    let reason = format!("{}\u{1b}\n", "é".repeat(200));
    let value = combined(Err(anyhow::anyhow!(reason)), Ok(()), Ok(())).unwrap();
    assert!(value.len() <= 256 && !value.chars().any(char::is_control));
}
