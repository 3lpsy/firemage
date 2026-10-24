use firemage_network_types::{GuestGateway, NetworkIdentity};

#[test]
fn fresh_host_inspection_rejects_an_uncatalogued_local_guest_identity() {
    let identity = NetworkIdentity::new(vec![
        GuestGateway::new("127.0.0.1".parse().unwrap(), "127.0.0.2".parse().unwrap()).unwrap(),
    ])
    .unwrap();
    assert!(
        firemage_network::host_addresses(None)
            .unwrap()
            .contains(&"127.0.0.1".parse().unwrap())
    );
    assert!(firemage_network::ensure_host_identity(&identity, None).is_err());
    assert!(firemage_network::ensure_host_identity(&identity, Some("not-the-loopback")).is_err());
}
