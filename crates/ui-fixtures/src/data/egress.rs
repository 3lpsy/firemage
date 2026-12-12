use std::collections::BTreeMap;

use firemage_wire::{
    CatalogEgressPolicy, CatalogUpstreamProxy, DestinationDns, EgressPolicy, EgressPolicyInput,
    EgressPolicyReference, EgressVmReference, HttpProxy, HttpRule, RuleAction, SchemeMatch,
    UdpCapability, UdpCapabilityState, UnixTunnelGrantStatus, UpstreamProxy, UpstreamProxyInput,
};

use super::session::{
    CLOCK_EPOCH_MS, DEMO_POLICY_ID, DEMO_POLICY_SECONDARY_ID, DEMO_PROXY_ID,
    DEMO_PROXY_SECONDARY_ID, DEMO_USER_ID, DEMO_VM_ID,
};

pub fn demo_egress_policies() -> Vec<CatalogEgressPolicy> {
    vec![
        CatalogEgressPolicy {
            id: DEMO_POLICY_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            revision: 2,
            input: EgressPolicyInput {
                alias: "ci-packages".to_owned(),
                policy: EgressPolicy {
                    socks_listener: None,
                    socks: Vec::new(),
                    sources: Vec::new(),
                    http: Some(HttpProxy {
                        port: 3128,
                        rules: vec![HttpRule {
                            connection: None,
                            resolved: None,
                            client_identity: None,
                            websocket: None,
                            upstream: None,
                            action: RuleAction::Allow,
                            headers: BTreeMap::new(),
                            signing: None,
                            host: "packages.example.test".to_owned(),
                            port: Some(443),
                            scheme: SchemeMatch::Https,
                            methods: vec!["GET".to_owned(), "HEAD".to_owned()],
                            path_prefix: "/".to_owned(),
                            allowed_ips: Vec::new(),
                            timeout_secs: Some(30),
                            clients: Vec::new(),
                            rewrite_host: None,
                        }],
                        upstream_ca_pem: None,
                    }),
                    tunnels: Vec::new(),
                },
            },
            vm_count: 1,
            vms: vec![EgressVmReference {
                id: DEMO_VM_ID.to_owned(),
                owner_id: DEMO_USER_ID.to_owned(),
                name: "sandbox-worker".to_owned(),
                state: "running".to_owned(),
                error: None,
            }],
        },
        CatalogEgressPolicy {
            id: DEMO_POLICY_SECONDARY_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            revision: 1,
            input: EgressPolicyInput {
                alias: "dev-tools".to_owned(),
                policy: EgressPolicy {
                    socks_listener: None,
                    socks: Vec::new(),
                    sources: Vec::new(),
                    http: None,
                    tunnels: Vec::new(),
                },
            },
            vm_count: 0,
            vms: Vec::new(),
        },
    ]
}

pub fn demo_egress_proxies() -> Vec<CatalogUpstreamProxy> {
    vec![
        CatalogUpstreamProxy {
            udp_capability: UdpCapability {
                state: UdpCapabilityState::Disabled,
                checked_at_ms: Some(CLOCK_EPOCH_MS - 300_000),
            },
            id: DEMO_PROXY_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            revision: 1,
            input: UpstreamProxyInput {
                alias: "corp-egress".to_owned(),
                proxy: UpstreamProxy {
                    ca_secret: None,
                    udp: None,
                    url: "http://proxy.example.test:8080".to_owned(),
                    dns: DestinationDns::Proxy,
                    delegated_dns_hosts: Default::default(),
                    username: None,
                    password: None,
                    ca_pem: None,
                },
                ca_secret: None,
            },
            vm_count: 1,
            vms: vec![EgressVmReference {
                id: DEMO_VM_ID.to_owned(),
                owner_id: DEMO_USER_ID.to_owned(),
                name: "sandbox-worker".to_owned(),
                state: "running".to_owned(),
                error: None,
            }],
            policy_count: 1,
            policies: vec![EgressPolicyReference {
                id: DEMO_POLICY_ID.to_owned(),
                alias: "ci-packages".to_owned(),
            }],
            server_trust_count: 0,
            server_trusts: Vec::new(),
        },
        CatalogUpstreamProxy {
            udp_capability: UdpCapability {
                state: UdpCapabilityState::Disabled,
                checked_at_ms: None,
            },
            id: DEMO_PROXY_SECONDARY_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            revision: 1,
            input: UpstreamProxyInput {
                alias: "backup-egress".to_owned(),
                proxy: UpstreamProxy {
                    ca_secret: None,
                    udp: None,
                    url: "http://backup-proxy.example.test:8080".to_owned(),
                    dns: DestinationDns::Server,
                    delegated_dns_hosts: Default::default(),
                    username: None,
                    password: None,
                    ca_pem: None,
                },
                ca_secret: None,
            },
            vm_count: 0,
            vms: Vec::new(),
            policy_count: 0,
            policies: Vec::new(),
            server_trust_count: 0,
            server_trusts: Vec::new(),
        },
    ]
}

pub fn demo_unix_grants() -> Vec<UnixTunnelGrantStatus> {
    vec![UnixTunnelGrantStatus {
        name: "build-cache".to_owned(),
        status: "available".to_owned(),
        peer_uid: Some(1000),
        peer_uid_source: Some("configured".to_owned()),
    }]
}
