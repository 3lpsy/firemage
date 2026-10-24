use crate::{
    DelegatedHosts, DestinationDns, GrantOwner, GrantProxy, OutboundConnection,
    OutboundDnsDelegation, OutboundRoute, OwnerRef, ProxyRef,
};

#[test]
fn legacy_and_ambiguous_routes_require_migration() {
    for text in [
        r#"{}"#,
        r#"{"route":{"mode":"default"}}"#,
        r#"{"route":{"mode":"inline","proxy":{"url":"http://proxy.test"}}}"#,
        r#"{"route":{"mode":"direct","proxy":"ignored"}}"#,
        r#"{"route":{"mode":"proxy","proxy":"id","password":"hidden"}}"#,
    ] {
        assert!(
            serde_json::from_str::<OutboundConnection>(text).is_err(),
            "{text}"
        );
    }
}

#[test]
fn dns_override_requires_a_proxy_and_preserves_its_explicit_default() {
    let mut connection = OutboundConnection::direct();
    assert_eq!(
        connection
            .effective_dns(Some(DestinationDns::Proxy))
            .unwrap(),
        DestinationDns::Server
    );
    connection.dns = Some(DestinationDns::Proxy);
    assert!(connection.validate().is_err());
    connection.route = OutboundRoute::Proxy {
        proxy: "owned-proxy".into(),
    };
    assert_eq!(
        connection
            .effective_dns(Some(DestinationDns::Server))
            .unwrap(),
        DestinationDns::Proxy
    );
    connection.dns = None;
    assert_eq!(
        connection
            .effective_dns(Some(DestinationDns::Proxy))
            .unwrap(),
        DestinationDns::Proxy
    );
    assert!(connection.effective_dns(None).is_err());
    connection.dns = Some(DestinationDns::Server);
    assert_eq!(
        connection.effective_dns(None).unwrap(),
        DestinationDns::Server
    );
}

#[test]
fn malformed_proxy_references_are_rejected() {
    for proxy in [
        String::new(),
        " x".into(),
        "x ".into(),
        "x\ny".into(),
        "x".repeat(129),
    ] {
        assert!(OutboundRoute::Proxy { proxy }.validate().is_err());
    }
}

#[test]
fn explicit_connections_round_trip_without_inventing_dns_overrides() {
    for connection in [
        OutboundConnection::direct(),
        OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: "11111111-1111-4111-8111-111111111111".into(),
            },
            dns: Some(DestinationDns::Server),
        },
    ] {
        connection.validate().unwrap();
        let text = toml::to_string(&connection).unwrap();
        assert_eq!(
            toml::from_str::<OutboundConnection>(&text).unwrap(),
            connection
        );
        let text = serde_json::to_string(&connection).unwrap();
        assert_eq!(
            serde_json::from_str::<OutboundConnection>(&text).unwrap(),
            connection
        );
    }
}

#[test]
fn dns_delegation_is_scoped_to_names_and_domain_boundaries() {
    let mut grant = OutboundDnsDelegation {
        owner: GrantOwner::Id(OWNER.into()),
        proxy: GrantProxy::Id(PROXY.into()),
        hosts: vec!["*.example.com".into(), "exact.test".into()],
    };
    grant.validate().unwrap();
    let hosts = DelegatedHosts::new(grant.hosts.clone()).unwrap();
    for allowed in ["a.example.com", "deep.a.example.com", "EXACT.TEST."] {
        assert!(grant.is_host_allowed(allowed));
        assert!(hosts.is_allowed(allowed));
    }
    for refused in [
        "example.com",
        "badexample.com",
        "exact.test.other",
        "127.0.0.1",
    ] {
        assert!(!grant.is_host_allowed(refused));
        assert!(!hosts.is_allowed(refused));
    }
    for invalid in [
        "*",
        "*.127.0.0.1",
        "example.com/path",
        "*.example.com.",
        "UPPER.test",
    ] {
        grant.hosts = vec![invalid.into()];
        assert!(grant.validate().is_err(), "{invalid}");
        assert!(
            DelegatedHosts::new(vec![invalid.into()]).is_err(),
            "{invalid}"
        );
    }
}

const OWNER: &str = "0000000a-0000-4000-8000-000000000001";
const PROXY: &str = "0000000b-0000-4000-8000-000000000002";

#[test]
fn grant_subjects_parse_by_id_or_name_and_round_trip_in_their_form() {
    for (text, owner, proxy) in [
        (
            format!("owner = '{OWNER}'\nproxy = '{PROXY}'"),
            GrantOwner::Id(OWNER.into()),
            GrantProxy::Id(PROXY.into()),
        ),
        (
            "owner_username = 'admin'\nproxy_alias = 'egress-gateway'".into(),
            GrantOwner::Username("admin".into()),
            GrantProxy::Alias("egress-gateway".into()),
        ),
        (
            format!("owner = '{OWNER}'\nproxy_alias = 'legacy alias'"),
            GrantOwner::Id(OWNER.into()),
            GrantProxy::Alias("legacy alias".into()),
        ),
        (
            format!("owner_username = 'admin'\nproxy = '{PROXY}'"),
            GrantOwner::Username("admin".into()),
            GrantProxy::Id(PROXY.into()),
        ),
    ] {
        let grant: OutboundDnsDelegation =
            toml::from_str(&format!("{text}\nhosts = ['git.example.com']")).unwrap();
        assert_eq!((&grant.owner, &grant.proxy), (&owner, &proxy), "{text}");
        grant.validate().unwrap();
        let json = serde_json::to_value(&grant).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 3, "{json}");
        assert_eq!(
            serde_json::from_value::<OutboundDnsDelegation>(json).unwrap(),
            grant
        );
    }
}

#[test]
fn grant_subjects_require_exactly_one_form_per_side() {
    for text in [
        format!("owner = '{OWNER}'\nowner_username = 'admin'\nproxy = '{PROXY}'"),
        format!("owner = '{OWNER}'\nproxy = '{PROXY}'\nproxy_alias = 'gateway'"),
        format!("proxy = '{PROXY}'"),
        "owner_username = 'admin'".into(),
        format!("owner = '{OWNER}'\nproxy = '{PROXY}'\nunknown = 1"),
    ] {
        assert!(
            toml::from_str::<OutboundDnsDelegation>(&format!("{text}\nhosts = ['a.example']"))
                .is_err(),
            "{text}"
        );
    }
    let grant = OutboundDnsDelegation {
        owner: GrantOwner::Id("not-a-uuid".into()),
        proxy: GrantProxy::Alias("gateway".into()),
        hosts: vec!["a.example".into()],
    };
    assert!(grant.validate().is_err());
}

#[test]
fn dns_delegation_refuses_uppercase_ids() {
    let grant = |owner: &str, proxy: &str| OutboundDnsDelegation {
        owner: GrantOwner::Id(owner.into()),
        proxy: GrantProxy::Id(proxy.into()),
        hosts: vec!["git.example.com".into()],
    };
    grant(OWNER, PROXY).validate().unwrap();
    for (owner, proxy) in [
        (OWNER.to_uppercase(), PROXY.to_string()),
        (OWNER.to_string(), PROXY.to_uppercase()),
    ] {
        let error = grant(&owner, &proxy).validate().unwrap_err();
        assert!(error.to_string().contains("lowercase"), "{error}");
    }
}

#[test]
fn grants_match_ids_and_names_byte_for_byte() {
    let owner = OwnerRef {
        id: OWNER,
        username: "admin",
    };
    let proxy = ProxyRef {
        id: PROXY,
        alias: "egress-gateway",
    };
    let grant = |owner: GrantOwner, proxy: GrantProxy| OutboundDnsDelegation {
        owner,
        proxy,
        hosts: vec!["git.example.com".into()],
    };
    for matching in [
        grant(GrantOwner::Id(OWNER.into()), GrantProxy::Id(PROXY.into())),
        grant(
            GrantOwner::Username("admin".into()),
            GrantProxy::Alias("egress-gateway".into()),
        ),
        grant(
            GrantOwner::Id(OWNER.into()),
            GrantProxy::Alias("egress-gateway".into()),
        ),
    ] {
        assert!(matching.is_for(&owner, &proxy), "{matching:?}");
    }
    for other in [
        grant(
            GrantOwner::Username("ADMIN".into()),
            GrantProxy::Id(PROXY.into()),
        ),
        grant(
            GrantOwner::Username(OWNER.into()),
            GrantProxy::Id(PROXY.into()),
        ),
        grant(
            GrantOwner::Id(OWNER.into()),
            GrantProxy::Alias("Egress-Gateway".into()),
        ),
        grant(
            GrantOwner::Id(OWNER.into()),
            GrantProxy::Alias(PROXY.into()),
        ),
        grant(
            GrantOwner::Id(OWNER.to_uppercase()),
            GrantProxy::Id(PROXY.into()),
        ),
    ] {
        assert!(!other.is_for(&owner, &proxy), "{other:?}");
    }
    let mut foreign = grant(
        GrantOwner::Username("other".into()),
        GrantProxy::Id(PROXY.into()),
    );
    foreign.hosts = vec!["foreign.example.com".into()];
    let granted = DelegatedHosts::granted(
        [
            &grant(
                GrantOwner::Username("admin".into()),
                GrantProxy::Alias("egress-gateway".into()),
            ),
            &foreign,
        ],
        &owner,
        &proxy,
    );
    assert!(granted.is_allowed("git.example.com"));
    assert!(!granted.is_allowed("foreign.example.com"));
    assert!(DelegatedHosts::default().is_empty());
}
