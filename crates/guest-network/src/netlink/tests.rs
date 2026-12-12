use super::{
    RouteSocket, cleanup,
    codec::{self, Reply, attribute, attributes, integer, value},
    messages,
};
use firemage_network_types::SetupAddress;

fn setup(ipv6: bool) -> SetupAddress {
    SetupAddress {
        guest: if ipv6 { "fd70::2" } else { "10.0.0.2" }.parse().unwrap(),
        gateway: if ipv6 { "fd70::1" } else { "10.0.0.1" }.parse().unwrap(),
        prefix: if ipv6 { 128 } else { 24 },
    }
}

#[test]
fn address_routes_and_neighbor_encode_family_and_exact_identity() {
    for ipv6 in [false, true] {
        let config = setup(ipv6);
        let address = messages::address(7, &config);
        assert_eq!(
            address[0],
            if ipv6 { libc::AF_INET6 } else { libc::AF_INET } as u8
        );
        assert_eq!(address[1], config.prefix);
        assert_eq!(address[2] & 2 != 0, ipv6);
        assert_eq!(integer(&address[4..8]).unwrap(), 7);
        let attrs = attributes(&address[8..]).unwrap();
        assert_eq!(
            value(&attrs, 1).unwrap().unwrap(),
            messages::ip_bytes(config.guest)
        );
        let default = messages::default_route(7, &config);
        assert_eq!(default[1], 0);
        let attrs = attributes(&default[12..]).unwrap();
        assert_eq!(
            value(&attrs, 5).unwrap().unwrap(),
            messages::ip_bytes(config.gateway)
        );
        assert_eq!(
            value(&attrs, 7).unwrap().unwrap(),
            messages::ip_bytes(config.guest)
        );
        let neighbor = messages::neighbor(7, config.gateway, &[2, 1, 2, 3, 4, 5]);
        assert_eq!(
            u16::from_ne_bytes(neighbor[8..10].try_into().unwrap()),
            0x80
        );
        assert_eq!(neighbor[10] & 0x80 != 0, ipv6);
        let attrs = attributes(&neighbor[12..]).unwrap();
        assert_eq!(value(&attrs, 2).unwrap().unwrap(), [2, 1, 2, 3, 4, 5]);
    }
    let gateway = messages::gateway_route(7, &setup(true));
    assert_eq!(gateway[1], 128);
    assert_eq!(gateway[6], 253);
}

#[test]
fn cleanup_preserves_other_interfaces_link_local_and_non_main_routes() {
    let config = setup(true);
    let route = messages::default_route(7, &config);
    assert!(
        cleanup::deletion(libc::RTM_DELROUTE, &route, 7)
            .unwrap()
            .is_some()
    );
    assert!(
        cleanup::deletion(libc::RTM_DELROUTE, &route, 8)
            .unwrap()
            .is_none()
    );
    let mut local = route.clone();
    local[4] = 255;
    assert!(
        cleanup::deletion(libc::RTM_DELROUTE, &local, 7)
            .unwrap()
            .is_none()
    );
    let mut scoped = messages::gateway_route(
        7,
        &SetupAddress {
            gateway: "fe80::1".parse().unwrap(),
            ..config.clone()
        },
    );
    scoped[1] = 64;
    assert!(
        cleanup::deletion(libc::RTM_DELROUTE, &scoped, 7)
            .unwrap()
            .is_none()
    );
    let address = messages::address(7, &config);
    assert!(
        cleanup::deletion(libc::RTM_DELADDR, &address, 7)
            .unwrap()
            .is_some()
    );
    assert!(
        cleanup::deletion(libc::RTM_DELADDR, &address, 1)
            .unwrap()
            .is_none()
    );
    let mut link_local = address;
    link_local[3] = 253;
    assert!(
        cleanup::deletion(libc::RTM_DELADDR, &link_local, 7)
            .unwrap()
            .is_none()
    );
    let neighbor = messages::neighbor(7, "fe80::1".parse().unwrap(), &[2; 6]);
    assert!(
        cleanup::deletion(libc::RTM_DELNEIGH, &neighbor, 7)
            .unwrap()
            .is_none()
    );
}

#[test]
fn kernel_errors_truncation_and_interrupted_dumps_fail_closed() {
    let error = codec::request(2, 0, 9, &(-libc::EPERM).to_ne_bytes());
    assert_eq!(
        Reply::new(9, None)
            .decode(&error)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EPERM)
    );
    let ack = codec::request(2, 0, 9, &0i32.to_ne_bytes());
    assert!(Reply::new(9, None).decode(&ack).unwrap());
    assert!(!Reply::new(10, None).decode(&ack).unwrap());
    assert!(Reply::new(9, None).decode(&ack[..ack.len() - 1]).is_err());
    let interrupted = codec::request(3, 0x10, 9, &0i32.to_ne_bytes());
    assert!(
        Reply::new(9, Some(libc::RTM_NEWADDR))
            .decode(&interrupted)
            .is_err()
    );
    let mut malformed = ack;
    malformed[..4].copy_from_slice(&1u32.to_ne_bytes());
    assert!(Reply::new(9, None).decode(&malformed).is_err());
}

#[test]
fn dumps_wait_for_done_and_enforce_resource_limits() {
    let mut reply = Reply::new(1, Some(libc::RTM_NEWADDR));
    let entry = codec::request(libc::RTM_NEWADDR, 2, 1, &messages::address(7, &setup(true)));
    for _ in 0..codec::MAX_MESSAGES {
        assert!(!reply.decode(&entry).unwrap());
    }
    assert!(reply.decode(&entry).is_err());
    let mut reply = Reply::new(1, Some(libc::RTM_NEWADDR));
    assert!(
        !reply
            .decode(&codec::request(2, 0, 1, &0i32.to_ne_bytes()))
            .unwrap()
    );
    assert!(!reply.decode(&entry).unwrap());
    assert!(
        reply
            .decode(&codec::request(3, 2, 1, &0i32.to_ne_bytes()))
            .unwrap()
    );
    assert_eq!(reply.messages.len(), 1);
    assert!(
        Reply::new(1, None)
            .decode(&vec![0; codec::MAX_BYTES + 1])
            .is_err()
    );
}

#[test]
fn attributes_reject_bad_lengths_duplicates_and_preserve_padding() {
    let mut bytes = Vec::new();
    attribute(&mut bytes, 2, &[2, 1, 2, 3, 4, 5]);
    attribute(&mut bytes, 1, &[1, 2, 3, 4]);
    let attrs = attributes(&bytes).unwrap();
    assert_eq!(value(&attrs, 2).unwrap().unwrap(), [2, 1, 2, 3, 4, 5]);
    assert!(attributes(&bytes[..bytes.len() - 1]).is_err());
    attribute(&mut bytes, 2, &[0; 6]);
    assert!(value(&attributes(&bytes).unwrap(), 2).is_err());
}

#[test]
fn netlink_reads_real_kernel_dumps_without_changing_networking() {
    let mut socket = RouteSocket::open().unwrap();
    for (kind, size) in [
        (libc::RTM_GETADDR, 8),
        (libc::RTM_GETROUTE, 12),
        (libc::RTM_GETNEIGH, 12),
    ] {
        let messages = socket.dump(kind, size).unwrap();
        assert!(messages.iter().all(|message| message.len() >= size));
    }
}

#[test]
fn ipv4_pool_targets_use_the_gateway_instead_of_direct_neighbor_resolution() {
    let config = setup(false);
    let gateway = messages::gateway_route(7, &config);
    let pool = messages::allocation_route(7, &config).unwrap();
    let default = messages::default_route(7, &config);
    let routes = [gateway, pool, default];
    for destination in ["10.0.0.1", "10.0.0.254", "192.0.2.10"] {
        let destination: std::net::Ipv4Addr = destination.parse().unwrap();
        let selected = routes
            .iter()
            .filter(|route| {
                let attrs = attributes(&route[12..]).unwrap();
                let prefix = route[1];
                let mask = if prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - prefix)
                };
                let network = value(&attrs, 1)
                    .unwrap()
                    .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
                    .unwrap_or(0);
                u32::from(destination) & mask == network
            })
            .max_by_key(|route| route[1])
            .unwrap();
        let attrs = attributes(&selected[12..]).unwrap();
        let neighbor = value(&attrs, 5)
            .unwrap()
            .map(|bytes| std::net::Ipv4Addr::from(<[u8; 4]>::try_from(bytes).unwrap()))
            .unwrap_or(destination);
        assert_eq!(neighbor.to_string(), "10.0.0.1");
    }
    assert!(messages::allocation_route(7, &setup(true)).is_none());
}

#[test]
fn ipv4_zero_prefix_is_rejected_before_setup_and_encodes_without_shift_overflow() {
    let mut address = setup(false);
    address.prefix = 0;
    let config = firemage_network_types::NetworkSetup {
        interface: "eth0".into(),
        gateway_mac: "02:01:02:03:04:05".into(),
        addresses: vec![address.clone()],
    };
    assert!(config.ensure_valid().is_err());
    let route = messages::allocation_route(7, &address).unwrap();
    assert_eq!(route[1], 0);
    let attrs = attributes(&route[12..]).unwrap();
    assert_eq!(value(&attrs, 1).unwrap().unwrap(), [0, 0, 0, 0]);
    assert_eq!(value(&attrs, 5).unwrap().unwrap(), [10, 0, 0, 1]);
}
