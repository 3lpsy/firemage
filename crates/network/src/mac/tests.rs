#[test]
fn gateway_mac_rejects_multicast_zero_and_command_fragments() {
    assert_eq!(
        super::validated_mac("02:AA:00:11:22:33").unwrap(),
        "02:aa:00:11:22:33"
    );
    for mac in [
        "00:00:00:00:00:00",
        "ff:ff:ff:ff:ff:ff",
        "01:00:00:00:00:00",
        "02:00:00:00:00:zz",
        "02:00:00:00:00:00 dev eth0",
        "2:00:00:00:00:00",
    ] {
        assert!(super::validated_mac(mac).is_err(), "{mac}");
    }
}
