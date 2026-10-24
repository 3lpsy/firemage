use crate::*;
fn raw() -> ServiceMapDefinition {
    ServiceMapDefinition {
        alias: "ssh".into(),
        enabled: false,
        listener: ServiceListener::Tcp {
            bind: ServiceBind {
                address: "127.0.0.1".parse().unwrap(),
                port: 2222,
            },
        },
        routes: vec![ServiceRoute {
            guest_family: Default::default(),
            id: uuid::Uuid::new_v4().to_string(),
            name: "ssh".into(),
            hostnames: vec![],
            guest_port: 22,
            backend: ServiceBackend::Plain,
            websocket: false,
        }],
        limits: ServiceLimits::default(),
        monitoring: ServiceMonitoring::Off,
    }
}
#[test]
fn validates_modes_names_and_opt_in() {
    let mut map = raw();
    assert!(map.ensure_valid().is_ok());
    let mut json = serde_json::to_value(&map).unwrap();
    json.as_object_mut().unwrap().remove("enabled");
    json.as_object_mut().unwrap().remove("monitoring");
    let old: ServiceMapDefinition = serde_json::from_value(json).unwrap();
    assert!(!old.enabled);
    assert_eq!(old.monitoring, ServiceMonitoring::Off);
    map.routes[0].websocket = true;
    assert!(map.ensure_valid().is_err());
    map.routes[0].websocket = false;
    map.routes[0].hostnames.push("example.com".into());
    assert!(map.ensure_valid().is_err());
    for value in [
        "example.com:443",
        "*.example.com",
        "1.2.3.4",
        "1.2.3",
        "example.com.",
        "a..com",
        "https://example.com",
        "-a.com",
    ] {
        assert!(normalize_hostname(value).is_err(), "{value}");
    }
    assert_eq!(
        normalize_hostname("API.Example.com").unwrap(),
        "api.example.com"
    );
}
#[test]
fn host_grants_require_explicit_risk_permissions() {
    let map = raw();
    let mut host = ServiceMapHostPolicy::default();
    assert!(host.ensure_allowed("user", &map).is_err());
    host.enabled = true;
    host.grants.push(ServiceBindGrant {
        addresses: vec!["127.0.0.1/32".parse().unwrap()],
        ports: vec![ServicePortRange {
            first: 2222,
            last: 2222,
        }],
        modes: vec![ServiceListenerMode::Tcp],
        ..Default::default()
    });
    assert!(host.ensure_allowed("user", &map).is_ok());
    let mut external = map.clone();
    external.listener = ServiceListener::Tcp {
        bind: ServiceBind {
            address: "0.0.0.0".parse().unwrap(),
            port: 2222,
        },
    };
    assert!(host.ensure_allowed("user", &external).is_err());
    assert!(map.listener.is_bind_conflicting(&external.listener));
    external.listener = ServiceListener::Udp {
        bind: external.listener.bind().clone(),
    };
    assert!(!map.listener.is_bind_conflicting(&external.listener));
}

#[test]
fn tls_identity_mapping_requires_complete_unique_route_coverage() {
    let mut map = raw();
    map.routes[0].hostnames = vec!["a.example.test".into()];
    let identity = ServiceTlsIdentity {
        hostnames: vec!["a.example.test".into()],
        certificate: ServiceSecretRef {
            secret: "certificate".into(),
        },
        private_key: ServiceSecretRef {
            secret: "private_key".into(),
        },
    };
    map.listener = ServiceListener::Http {
        bind: map.listener.bind().clone(),
        tls: Some(ServiceFrontendTls {
            identities: vec![identity.clone()],
        }),
    };
    assert!(map.ensure_valid().is_ok());
    assert_eq!(map.secret_names(), vec!["certificate", "private_key"]);
    if let ServiceListener::Http { tls: Some(tls), .. } = &mut map.listener {
        tls.identities.push(identity);
    }
    assert!(map.ensure_valid().is_err());
}
