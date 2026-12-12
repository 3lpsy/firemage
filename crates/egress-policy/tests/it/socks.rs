use firemage_egress_policy::{Decision, EgressPolicy, SocksTransport, UpstreamProxy, decide_socks};

fn policy(rules: serde_json::Value) -> EgressPolicy {
    serde_json::from_value(serde_json::json!({ "socks": rules })).unwrap()
}

#[test]
fn socks_denies_override_ordered_allows_without_authorizing_ip_only_requests() {
    let policy = policy(serde_json::json!([
        {"transport":"tcp", "destination":{"kind":"host","host":"*.example.com"},"ports":{"first":443,"last":443},"connection":{"route":{"mode":"direct"}}},
        {"action":"deny", "transport":"tcp", "destination":{"kind":"host","host":"private.example.com"},"ports":{"first":1,"last":65535}},
        {"transport":"udp", "destination":{"kind":"network","cidr":"192.0.2.0/24"},"ports":{"first":53,"last":53},"connection":{"route":{"mode":"direct"}}}
    ]));
    policy.validate().unwrap();
    assert_eq!(
        decide_socks(
            &policy.socks,
            SocksTransport::Tcp,
            "public.example.com",
            443
        ),
        Decision::Allow(0)
    );
    assert_eq!(
        decide_socks(
            &policy.socks,
            SocksTransport::Tcp,
            "private.example.com",
            443
        ),
        Decision::Deny(Some(1))
    );
    assert_eq!(
        decide_socks(
            &policy.socks,
            SocksTransport::Udp,
            "public.example.com",
            443
        ),
        Decision::Deny(None)
    );
    assert_eq!(
        decide_socks(&policy.socks, SocksTransport::Tcp, "192.0.2.1", 443),
        Decision::Deny(None)
    );
    assert_eq!(
        decide_socks(&policy.socks, SocksTransport::Udp, "192.0.2.1", 53),
        Decision::Allow(2)
    );
    assert_eq!(
        decide_socks(&policy.socks, SocksTransport::Udp, "192.0.3.1", 53),
        Decision::Deny(None)
    );
}

#[test]
fn socks_routes_are_explicit_and_catalog_references_roundtrip() {
    let rule = serde_json::json!({"transport":"udp", "destination":{"kind":"host","host":"dns.example.com"},"ports":{"first":53,"last":53},"connection":{"route":{"mode":"proxy","proxy":"resolver"},"dns":"server"}});
    let mut document = policy(serde_json::json!([rule]));
    document.validate().unwrap();
    assert_eq!(
        document.proxy_references().into_iter().collect::<Vec<_>>(),
        ["resolver"]
    );
    document
        .map_proxy_references(|reference| Ok(format!("owned-{reference}")))
        .unwrap();
    assert_eq!(
        document.proxy_references().into_iter().collect::<Vec<_>>(),
        ["owned-resolver"]
    );
    let mut missing = rule.clone();
    missing.as_object_mut().unwrap().remove("connection");
    assert!(policy(serde_json::json!([missing])).validate().is_err());
    let mut deny = rule.clone();
    deny["action"] = "deny".into();
    assert!(policy(serde_json::json!([deny])).validate().is_err());
    let mut filtered = rule;
    filtered["allowed_ips"] = serde_json::json!(["192.0.2.0/24"]);
    filtered["connection"]["dns"] = "proxy".into();
    assert!(policy(serde_json::json!([filtered])).validate().is_err());
}

#[test]
fn udp_capability_is_disabled_by_default_and_rejects_http_upstreams() {
    let mut proxy: UpstreamProxy =
        serde_json::from_value(serde_json::json!({"url":"http://proxy.example.com:8080"})).unwrap();
    assert!(proxy.udp.is_none());
    proxy.udp = Some(Default::default());
    assert!(proxy.validate().is_err());
    proxy.url = "socks5://proxy.example.com:1080".into();
    proxy.validate().unwrap();
}

#[test]
fn catalog_udp_options_cannot_authorize_separate_relays() {
    assert!(
        serde_json::from_value::<UpstreamProxy>(serde_json::json!({
            "url":"socks5://proxy.example:1080",
            "udp":{"approved_relays":["0.0.0.0/0"]}
        }))
        .is_err()
    );
}

#[test]
fn mapped_ipv4_networks_match_canonical_addresses_for_allow_and_deny() {
    let mut policy = policy(serde_json::json!([
        {"transport":"tcp", "destination":{"kind":"network","cidr":"::ffff:192.0.2.0/120"},"ports":{"first":443,"last":443},"connection":{"route":{"mode":"direct"}}},
        {"action":"deny", "transport":"tcp", "destination":{"kind":"network","cidr":"::ffff:192.0.2.1/128"},"ports":{"first":443,"last":443}}
    ]));
    policy.validate().unwrap();
    for host in ["192.0.2.1", "::ffff:192.0.2.1"] {
        assert_eq!(
            decide_socks(&policy.socks, SocksTransport::Tcp, host, 443),
            Decision::Deny(Some(1))
        );
    }
    for host in ["192.0.2.2", "::ffff:192.0.2.2"] {
        assert_eq!(
            decide_socks(&policy.socks, SocksTransport::Tcp, host, 443),
            Decision::Allow(0)
        );
    }
    policy.socks[0].destination = firemage_egress_policy::SocksDestination::Network {
        cidr: "192.0.2.0/24".parse().unwrap(),
    };
    assert_eq!(
        decide_socks(&policy.socks, SocksTransport::Tcp, "192.0.2.1", 443),
        Decision::Deny(Some(1))
    );
}
