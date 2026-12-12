use super::super::fingerprints::{self, Route};
use serde_json::{Value, json};

#[test]
fn kernel_link_local_anycast_requires_exact_subnet_and_closed_attributes() {
    let mac = "02:01:02:03:04:05";
    let device = "proof";
    let route = json!({"dev":device,"dst":"fe80::","flags":[],"metric":0,
                       "pref":"medium","protocol":"2","table":"255","type":"4"});
    assert!(fingerprints::is_kernel_ipv6_link_route(&route, mac, device));
    let mut symbolic = route.clone();
    symbolic["type"] = json!("anycast");
    symbolic["protocol"] = json!("kernel");
    symbolic["table"] = json!("local");
    symbolic["scope"] = json!("global");
    symbolic["pref"] = json!(0);
    symbolic["dst"] = json!("fe80::/128");
    symbolic["flags"] = json!(["linkdown"]);
    assert!(fingerprints::is_kernel_ipv6_link_route(
        &symbolic, mac, device
    ));
    for (key, value) in [
        ("dst", json!("fe80::/64")),
        ("dst", json!("fe80::/0")),
        ("dst", json!("fe80::1")),
        ("dst", json!("fd70::")),
        ("table", json!(254)),
        ("type", json!(1)),
        ("type", json!(2)),
        ("protocol", json!(4)),
        ("metric", json!(256)),
        ("scope", json!(253)),
        ("pref", json!("low")),
        ("prefsrc", json!("fe80::1:2ff:fe03:405")),
        ("prefsrc", Value::Null),
        ("flags", json!(["onlink"])),
        ("dev", json!("foreign")),
        ("gateway", json!("fe80::2")),
        ("expires", json!(60)),
    ] {
        let mut changed = route.clone();
        changed[key] = value;
        assert!(
            !fingerprints::is_kernel_ipv6_link_route(&changed, mac, device),
            "accepted changed anycast route: {changed}"
        );
    }
    assert!(!fingerprints::is_kernel_ipv6_link_route(
        &route, "invalid", device
    ));
}

#[test]
#[ignore = "requires user/network namespaces and iproute2"]
fn actual_numeric_routes_keep_closed_fingerprints_and_fallthrough() {
    let script = r#"
set -eu
ip link add proof type veth peer name peer
ip link set proof up
ip link set peer up
ip addr add 198.18.10.1/32 dev proof
ip -6 addr add fd70::1/128 dev proof nodad
ip -4 route add 198.18.10.2/32 table 61822 proto 242 scope link metric 0 dev proof src 198.18.10.1
ip -6 route add fd70::2/128 table 61822 proto 242 scope global metric 1024 dev proof src fd70::1
ip -4 rule add priority 100 lookup 61822 protocol 242
ip -6 rule add priority 100 lookup 61822 protocol 242
ip -4 route add 198.18.0.0/16 table 52000 dev peer
ip -4 rule add priority 5270 lookup 52000
ip -4 -j -N route show table 61822
ip -6 -j -N route show table 61822
ip -4 -j -N rule show
ip -4 -j -N route get 198.18.10.2 from 198.18.10.1 fibmatch
ip -4 -j -N route get 198.18.20.3
ip -4 route replace unreachable 198.18.10.2/32 table 61822 proto 242 metric 0 scope global
ip -6 route replace unreachable fd70::2/128 table 61822 proto 242 metric 1024 scope global
ip -4 -j -N route show table 61822
ip -6 -j -N route show table 61822
ip -4 -j -N route show table 52000
ip -4 route add 198.18.10.3/32 dev proof
ip -6 route add fd70::3/128 dev proof
ip -4 -j -N route show table main
ip -6 -j -N route show table main
"#;
    let output = std::process::Command::new("unshare")
        .args(["--user", "--map-root-user", "--net", "sh", "-c", script])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = String::from_utf8(output.stdout).unwrap();
    let rows = output
        .lines()
        .map(|line| serde_json::from_str::<Vec<Value>>(line).unwrap())
        .collect::<Vec<_>>();
    for (index, ipv6) in [(0, false), (1, true), (5, false), (6, true)] {
        assert_eq!(rows[index].len(), 1);
        let route = Route::owned(&rows[index][0], ipv6).unwrap();
        assert_eq!(route.unreachable, index >= 5);
        if index >= 5 {
            assert!(route.device.is_none() && route.source.is_none());
        }
        let mut foreign = rows[index][0].clone();
        foreign["metric"] = Value::from(99);
        assert!(Route::owned(&foreign, ipv6).is_err());
    }
    assert!(
        rows[2]
            .iter()
            .any(|row| fingerprints::is_owned_rule(row, 61822, 100))
    );
    assert_eq!(rows[3][0]["dev"], "proof");
    assert_eq!(fingerprints::table(&rows[3][0]).unwrap(), 61822);
    assert_eq!(rows[4][0]["dev"], "peer");
    assert_eq!(fingerprints::table(&rows[4][0]).unwrap(), 52000);
    assert_eq!(rows[7][0]["dst"], "198.18.0.0/16");
    assert_eq!(rows[7][0]["dev"], "peer");
    for (index, guest, gateway) in [(8, "198.18.10.3", "198.18.10.1"), (9, "fd70::3", "fd70::1")] {
        let pair = firemage_network_types::GuestGateway::new(
            guest.parse().unwrap(),
            gateway.parse().unwrap(),
        )
        .unwrap();
        let route = rows[index]
            .iter()
            .find(|row| fingerprints::exact_destination(row) == Some(pair.guest()))
            .unwrap();
        super::super::legacy_routes::LegacyRoute::prove(route, pair, "proof").unwrap();
        let mut foreign = route.clone();
        foreign["protocol"] = Value::from(4);
        assert!(super::super::legacy_routes::LegacyRoute::prove(&foreign, pair, "proof").is_err());
        foreign = route.clone();
        foreign["gateway"] = Value::from(gateway);
        assert!(super::super::legacy_routes::LegacyRoute::prove(&foreign, pair, "proof").is_err());
    }
}
