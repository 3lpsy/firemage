#[test]
fn iso_interval_matches_usb_core_speed_clamping() {
    use firemage_usbip_protocol::TransferType::Isochronous;
    assert_eq!(super::effective(0, 3, Isochronous), 0);
    assert_eq!(super::effective(16, 2, Isochronous), 1024);
    assert_eq!(super::effective(16, 3, Isochronous), 8192);
    assert_eq!(super::effective(16, 5, Isochronous), 32768);
    assert_eq!(super::effective(2, 6, Isochronous), 2);
}

#[test]
fn interrupt_interval_uses_linear_low_full_speed_and_exponential_high_super_speed() {
    use firemage_usbip_protocol::TransferType::Interrupt;
    assert_eq!(super::effective(0, 2, Interrupt), 0);
    assert_eq!(super::effective(10, 1, Interrupt), 8);
    assert_eq!(super::effective(255, 2, Interrupt), 128);
    assert_eq!(super::effective(4, 3, Interrupt), 8);
    assert_eq!(super::effective(16, 3, Interrupt), 8192);
    assert_eq!(super::effective(16, 6, Interrupt), 32768);
}
