use super::{catalog::Catalog, policy};
use firemage_wire::{DestinationDns, OutboundRoute, UpstreamProxy};

fn proxy() -> UpstreamProxy {
    serde_json::from_value(
        serde_json::json!({"url":"http://proxy.example.com:3128", "dns":"proxy"}),
    )
    .unwrap()
}
fn catalog() -> Catalog {
    Catalog {
        existing: Vec::new(),
        planned: Vec::new(),
    }
}

#[test]
fn inherited_and_direct_rules_preserve_routes_and_cidr_dns() {
    let owner = uuid::Uuid::new_v4().to_string();
    let mut catalog = catalog();
    let config = firemage_config::Server {
        egress_upstream: Some(proxy()),
        ..Default::default()
    };
    let mut policy = serde_json::from_value(serde_json::json!({"http":{"rules":[
        {"host":"one.example.com","scheme":"https"},
        {"host":"two.example.com","scheme":"https","upstream":{"mode":"direct"}},
        {"host":"three.example.com","scheme":"https","allowed_ips":["198.51.100.0/24"]}
    ]}}))
    .unwrap();
    let mut after = config.clone();
    policy::rewrite(&mut catalog, &owner, &config, &mut after, &mut policy).unwrap();
    let rules = &policy.http.unwrap().rules;
    assert_eq!(catalog.planned.len(), 1);
    assert!(matches!(
        rules[0].connection.as_ref().unwrap().route,
        OutboundRoute::Proxy { .. }
    ));
    assert_eq!(
        rules[0].connection.as_ref().unwrap().dns,
        Some(DestinationDns::Proxy)
    );
    assert!(matches!(
        rules[1].connection.as_ref().unwrap().route,
        OutboundRoute::Direct
    ));
    assert_eq!(
        rules[2].connection.as_ref().unwrap().dns,
        Some(DestinationDns::Server)
    );
    assert!(rules.iter().all(|rule| rule.upstream.is_none()));
    let grants = after.outbound_dns_delegations.unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].owner, firemage_config::GrantOwner::Id(owner));
    assert_eq!(
        grants[0].proxy,
        firemage_config::GrantProxy::Id(catalog.planned[0].id.clone())
    );
    assert_eq!(grants[0].hosts, ["one.example.com"]);
}

#[test]
fn legacy_policy_dns_grants_follow_rewritten_hosts_suffixes_and_tunnels() {
    let owner = uuid::Uuid::new_v4().to_string();
    let config = firemage_config::Server {
        egress_upstream: Some(proxy()),
        ..Default::default()
    };
    let mut after = config.clone();
    let mut catalog = catalog();
    let mut policy = serde_json::from_value(serde_json::json!({"http":{"rules":[
        {"host":"virtual.example", "rewrite_host":"REAL.EXAMPLE", "scheme":"https"},
        {"host":"*.service.example", "scheme":"https"},
        {"host":"blocked.example", "action":"deny"}
    ]},"tunnels":[{"name":"ssh","listen_port":2222,"target_host":"ssh.example","target_port":22}]}))
    .unwrap();
    policy::rewrite(&mut catalog, &owner, &config, &mut after, &mut policy).unwrap();
    let grants = after.outbound_dns_delegations.unwrap();
    for host in [
        "real.example",
        "one.service.example",
        "deep.one.service.example",
        "ssh.example",
    ] {
        assert!(
            grants.iter().any(|grant| grant.owner
                == firemage_config::GrantOwner::Id(owner.clone())
                && grant.proxy == firemage_config::GrantProxy::Id(catalog.planned[0].id.clone())
                && grant.is_host_allowed(host)),
            "{host}"
        );
    }
    for host in [
        "virtual.example",
        "blocked.example",
        "service.example",
        "foreign.example",
    ] {
        assert!(
            !grants.iter().any(|grant| grant.is_host_allowed(host)),
            "{host}"
        );
    }
}

#[test]
fn migration_rejects_unbounded_proxy_dns_patterns_before_cutover() {
    let owner = uuid::Uuid::new_v4().to_string();
    let config = firemage_config::Server {
        egress_upstream: Some(proxy()),
        ..Default::default()
    };
    for host in ["*", "api*.example.com", "*.example.*"] {
        let mut policy =
            serde_json::from_value(serde_json::json!({"http":{"rules":[{"host":host}]}})).unwrap();
        let error = policy::rewrite(
            &mut catalog(),
            &owner,
            &config,
            &mut config.clone(),
            &mut policy,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("explicitly select server DNS"),
            "{error:#}"
        );
    }
}

#[test]
fn migration_never_copies_another_owners_proxy_credentials() {
    let owner = uuid::Uuid::new_v4().to_string();
    let other = uuid::Uuid::new_v4().to_string();
    let mut proxy = proxy();
    proxy.username = Some(firemage_request_signing::ValueSource::Literal(
        "operator".into(),
    ));
    proxy.password = Some(firemage_request_signing::ValueSource::Secret {
        secret: "password".into(),
        prefix: String::new(),
    });
    let config = firemage_config::Server {
        egress_upstream: Some(proxy),
        outbound_proxy_owner: Some(owner.clone()),
        ..Default::default()
    };
    let mut catalog = catalog();
    assert!(catalog.legacy_default(&other, &config, true).is_err());
    assert!(catalog.planned.is_empty());
    assert!(catalog.legacy_default(&owner, &config, true).is_ok());
    assert_eq!(catalog.planned[0].owner, owner);
}

#[test]
fn oidc_migration_preserves_global_proxy_owner_and_dns() {
    let owner = uuid::Uuid::new_v4().to_string();
    let before = firemage_config::Server {
        oidc_issuer: Some("https://identity.example.com".into()),
        egress_upstream: Some(proxy()),
        outbound_proxy_owner: Some(owner.clone()),
        ..Default::default()
    };
    let mut after = before.clone();
    let mut catalog = catalog();
    super::oidc::rewrite(&mut catalog, &before, &mut after).unwrap();
    let selected = after.oidc_outbound.unwrap();
    assert_eq!(selected.owner.as_deref(), Some(owner.as_str()));
    assert_eq!(selected.connection.dns, Some(DestinationDns::Proxy));
    assert_eq!(
        selected.connection.route,
        OutboundRoute::Proxy {
            proxy: catalog.planned[0].id.clone()
        }
    );
    let grant = &after.outbound_dns_delegations.unwrap()[0];
    assert_eq!(grant.owner, firemage_config::GrantOwner::Id(owner));
    assert_eq!(
        grant.proxy,
        firemage_config::GrantProxy::Id(catalog.planned[0].id.clone())
    );
    assert_eq!(grant.hosts, ["identity.example.com"]);
}

#[test]
fn ownerless_legacy_oidc_requires_a_migration_choice() {
    let before = firemage_config::Server {
        oidc_issuer: Some("https://identity.example.com".into()),
        egress_upstream: Some(proxy()),
        ..Default::default()
    };
    let mut after = before.clone();
    let mut catalog = catalog();
    assert!(
        super::oidc::rewrite(&mut catalog, &before, &mut after)
            .unwrap_err()
            .to_string()
            .contains("--outbound-proxy-owner")
    );
    assert!(catalog.planned.is_empty());
    after.oidc_outbound = Some(firemage_config::OidcOutbound {
        connection: firemage_wire::OutboundConnection::direct(),
        owner: None,
    });
    super::oidc::rewrite(&mut catalog, &before, &mut after).unwrap();
    assert!(after.oidc_outbound.unwrap().connection.route.is_direct());
    assert!(catalog.planned.is_empty());
}
