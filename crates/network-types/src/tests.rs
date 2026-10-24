use super::*;
use std::net::IpAddr;

#[test]
fn numeric_hosts_and_mapped_cidrs_keep_their_address_family() {
    assert_eq!(canonical_host("2001:0DB8:0:0:0:0:0:1"), "2001:db8::1");
    assert_eq!(canonical_host("::ffff:192.0.2.1"), "192.0.2.1");
    let ipv6 = canonical_net("::/0".parse().unwrap()).unwrap();
    let mapped = canonical_net("::ffff:192.0.2.0/120".parse().unwrap()).unwrap();
    let destination: IpAddr = "::ffff:192.0.2.1".parse::<IpAddr>().unwrap().to_canonical();
    assert!(!ipv6.contains(&destination));
    assert!(mapped.contains(&destination));
    assert_eq!(mapped.to_string(), "192.0.2.0/24");
    assert!(canonical_net("::ffff:192.0.2.0/80".parse().unwrap()).is_err());
}

#[test]
fn identity_requires_unique_complete_families_and_stable_primary() {
    let ipv4 =
        GuestGateway::new("192.0.2.2".parse().unwrap(), "192.0.2.1".parse().unwrap()).unwrap();
    let ipv6 = GuestGateway::new("fd12::2".parse().unwrap(), "fd12::1".parse().unwrap()).unwrap();
    assert_eq!(
        NetworkIdentity::new(vec![ipv6, ipv4]).unwrap().primary(),
        ipv4
    );
    assert!(NetworkIdentity::new(vec![ipv4, ipv4]).is_err());
    assert!(NetworkIdentity::new(vec![]).is_err());
    assert!(GuestGateway::new(ipv4.guest(), ipv6.gateway()).is_err());
}
