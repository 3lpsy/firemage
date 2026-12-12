use super::*;
use serde_json::json;

fn network(value: serde_json::Value) -> NetworkSpec {
    serde_json::from_value(value).unwrap()
}
#[test]
fn old_ipv4_shape_and_complete_family_pairs() {
    let old = json!({"name":"net","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}});
    let spec = network(old.clone());
    spec.validate().unwrap();
    assert_eq!(serde_json::to_value(spec).unwrap(), old);
    for value in [
        json!({"name":"net"}),
        json!({"name":"net","subnet6":"fd12::/64"}),
        json!({"name":"net","gateway":"192.0.2.1"}),
    ] {
        assert!(network(value).validate().is_err());
    }
}
#[test]
fn api_network_serializes_family_gateways_at_the_root() {
    let definition = network(json!({"name":"collector","subnet":"198.19.251.0/24",
        "gateway":"198.19.251.1","subnet6":"fd00:251::/64","gateway6":"fd00:251::1",
        "policy":{"mode":"isolated"}}));
    definition.validate().unwrap();
    let row = Network {
        id: "1f7caa32-fbb4-4c20-842c-b2205d3014d6".into(),
        vm_count: None,
        spec: definition,
    };
    let value = serde_json::to_value(&row).unwrap();
    assert!(value.get("spec").is_none());
    assert_eq!(value["gateway"], "198.19.251.1");
    assert_eq!(value["gateway6"], "fd00:251::1");
    let decoded: Network = serde_json::from_value(value.clone()).unwrap();
    decoded.spec.validate().unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    println!("NETWORK_API_JSON={value}");
}
#[test]
fn ipv6_pool_and_host_identifier_validation() {
    for pool in [
        "::/0",
        "::ffff:192.0.2.0/120",
        "fe80::/64",
        "ff00::/8",
        "2002::/16",
        "2001::/32",
        "fd12::/127",
        "fd12::/128",
    ] {
        assert!(
            network(json!({"name":"net","subnet6":pool,"gateway6":"fd12::1"}))
                .validate()
                .is_err(),
            "{pool}"
        );
    }
    let spec = network(json!({"name":"net","subnet6":"fd12::/126","gateway6":"fd12::1"}));
    spec.validate().unwrap();
    let attachment: NetworkAttachment = serde_json::from_value(
        json!({"network":"net","address6":"fd12::3","mac":"02:00:00:00:00:02"}),
    )
    .unwrap();
    assert_eq!(
        spec.identity(&attachment)
            .unwrap()
            .primary()
            .guest()
            .to_string(),
        "fd12::3"
    );
    let mut wrong = attachment.clone();
    wrong.address = Some("192.0.2.2".parse().unwrap());
    assert!(spec.identity(&wrong).is_err());
    wrong.address = None;
    wrong.address6 = Some("fd12::".parse().unwrap());
    assert!(spec.identity(&wrong).is_err());
}
#[test]
fn omitted_identity_parses_skips_on_serialize_and_fails_resolution() {
    let spec = network(json!({"name":"net","subnet":"192.0.2.0/24","gateway":"192.0.2.1"}));
    let bare: NetworkAttachment = serde_json::from_value(json!({"network":"net"})).unwrap();
    assert_eq!(
        serde_json::to_value(&bare).unwrap(),
        json!({"network":"net"})
    );
    spec.ensure_attachable(&bare).unwrap();
    assert!(bare.is_partial(&spec) && bare.mac().is_err());
    let error = spec.identity(&bare).unwrap_err().to_string();
    assert!(
        error.contains("for each enabled family and a MAC"),
        "{error}"
    );
    let mut resolved = bare.clone();
    resolved.address = Some("192.0.2.9".parse().unwrap());
    assert!(spec.identity(&resolved).is_err());
    resolved.mac = Some("02:00:00:00:00:09".into());
    spec.identity(&resolved).unwrap();
    let wrong: NetworkAttachment =
        serde_json::from_value(json!({"network":"net","address6":"fd12::3"})).unwrap();
    assert!(spec.ensure_attachable(&wrong).is_err());
    let bad_mac: NetworkAttachment =
        serde_json::from_value(json!({"network":"net","mac":"01:00:00:00:00:01"})).unwrap();
    assert!(bad_mac.ensure_input_valid().is_err());
}
