use std::net::Ipv4Addr;

use firemage_wire::{
    ActivityEntry, ApiToken, ApiTokenScope, CreatedApiToken, CredentialProvider,
    CredentialProviderInput, MonitoringLevel, Network, NetworkPolicy, NetworkSpec, NetworkTraffic,
    OutboundConnection, ProviderSource, SecretCheck, SecretCheckStatus, SecretMetadata,
    SecretSource, Snapshot, SnapshotLimits, SnapshotRequirements, TrafficRun, User, VaultProvider,
    VmTraffic,
};
use ipnet::Ipv4Net;

use super::session::{
    CLOCK_EPOCH_MS, CLOCK_SECS, DEMO_JOB_ID, DEMO_MEMBER_ID, DEMO_NETWORK_ID, DEMO_PROVIDER_ID,
    DEMO_SNAP_ID, DEMO_USER_ID, DEMO_VM_ID,
};

pub fn demo_networks() -> Vec<Network> {
    vec![Network {
        id: DEMO_NETWORK_ID.to_owned(),
        vm_count: Some(2),
        spec: NetworkSpec {
            name: "sandbox-net".to_owned(),
            subnet: Ipv4Net::new(Ipv4Addr::new(10, 66, 0, 0), 24).ok(),
            gateway: Some(Ipv4Addr::new(10, 66, 0, 1)),
            subnet6: None,
            gateway6: None,
            policy: NetworkPolicy::FiremageOnly,
        },
    }]
}

pub fn demo_network_traffic() -> NetworkTraffic {
    NetworkTraffic {
        network: "sandbox-net".to_owned(),
        since: CLOCK_EPOCH_MS - 3_600_000,
        until: CLOCK_EPOCH_MS,
        vms: vec![
            VmTraffic {
                id: DEMO_VM_ID.to_owned(),
                name: "sandbox-worker".to_owned(),
                bytes_in: 4_820_400,
                bytes_out: 1_240_960,
                denied: 1,
                rows: 42,
                run: None,
                monitoring: Some(MonitoringLevel::Metadata),
            },
            VmTraffic {
                id: DEMO_JOB_ID.to_owned(),
                name: "nightly-check".to_owned(),
                bytes_in: 614_400,
                bytes_out: 98_304,
                denied: 0,
                rows: 8,
                run: Some(TrafficRun {
                    number: 2,
                    state: firemage_wire::RunState::Stopped,
                }),
                monitoring: Some(MonitoringLevel::Metadata),
            },
        ],
        top_destinations: vec![
            ("registry.example.test".to_owned(), 3_920_000),
            ("packages.example.test".to_owned(), 1_410_000),
        ],
        denied: 1,
    }
}

pub fn demo_snapshots() -> Vec<Snapshot> {
    vec![Snapshot {
        id: DEMO_SNAP_ID.to_owned(),
        owner_id: DEMO_USER_ID.to_owned(),
        alias: "clean-base".to_owned(),
        source_vm_name: "sandbox-worker".to_owned(),
        source_vm_id: Some(DEMO_VM_ID.to_owned()),
        created_at: CLOCK_SECS - 7_200,
        size_bytes: 128 * 1024 * 1024,
        expanded_bytes: 512 * 1024 * 1024,
        trusted: true,
        architecture: "x86_64".to_owned(),
        firecracker_version: "1.11.0".to_owned(),
        vcpus: 2,
        memory_mib: 1024,
        requirements: SnapshotRequirements {
            network: None,
            network_definition: None,
            initrd: false,
            drives: Vec::new(),
        },
    }]
}

pub fn demo_snapshot_limits() -> SnapshotLimits {
    SnapshotLimits {
        max_bytes: 4 * 1024 * 1024 * 1024,
    }
}

pub fn demo_secrets() -> Vec<SecretMetadata> {
    vec![
        SecretMetadata {
            name: "registry-pull-token".to_owned(),
            updated_at: CLOCK_SECS - 43_200,
            revision: 3,
            source: SecretSource::Stored,
            check: SecretCheck {
                status: SecretCheckStatus::Available,
                checked_at: Some(CLOCK_SECS - 600),
                reason: None,
            },
        },
        SecretMetadata {
            name: "vault-kv-token".to_owned(),
            updated_at: CLOCK_SECS - 86_400,
            revision: 1,
            source: SecretSource::Stored,
            check: SecretCheck {
                status: SecretCheckStatus::Available,
                checked_at: Some(CLOCK_SECS - 600),
                reason: None,
            },
        },
    ]
}

pub fn demo_credential_providers() -> Vec<CredentialProvider> {
    vec![CredentialProvider {
        id: DEMO_PROVIDER_ID.to_owned(),
        owner_id: DEMO_USER_ID.to_owned(),
        revision: 1,
        input: CredentialProviderInput {
            name: "vault-kv".to_owned(),
            source: ProviderSource::VaultKv(VaultProvider {
                address: "https://vault.example.test/".to_owned(),
                token_secret: "vault-kv-token".to_owned(),
                namespace: Some("sandbox".to_owned()),
                ca_secret: None,
                connection: OutboundConnection::direct(),
                cache_ttl_seconds: 60,
            }),
        },
    }]
}

pub fn demo_tokens() -> Vec<ApiToken> {
    vec![ApiToken {
        id: "tok-ci-provision".to_owned(),
        name: "ci-provision".to_owned(),
        expires_at: CLOCK_SECS + 30 * 86_400,
        scope: ApiTokenScope::Provision,
        current: false,
    }]
}

pub fn demo_created_token() -> CreatedApiToken {
    CreatedApiToken {
        id: "tok-ci-runner-preview".to_owned(),
        token: "fm_tok_demo_preview_0123456789abcdef0123456789abcdef".to_owned(),
        expires_at: CLOCK_SECS + 30 * 86_400,
        scope: ApiTokenScope::Full,
    }
}

pub fn demo_users() -> Vec<User> {
    vec![
        User {
            disabled: false,
            oidc_subject: Some("oidc-operator".to_owned()),
            oidc_issuer: Some("https://oidc.example.test".to_owned()),
            id: DEMO_USER_ID.to_owned(),
            username: "operator".to_owned(),
            admin: true,
        },
        User {
            disabled: false,
            oidc_subject: None,
            oidc_issuer: None,
            id: DEMO_MEMBER_ID.to_owned(),
            username: "viewer".to_owned(),
            admin: false,
        },
    ]
}

pub fn demo_activity() -> Vec<ActivityEntry> {
    vec![
        ActivityEntry {
            id: "act-1".to_owned(),
            at: CLOCK_SECS - 600,
            actor: "operator".to_owned(),
            action: "vm.start".to_owned(),
            resource: DEMO_VM_ID.to_owned(),
        },
        ActivityEntry {
            id: "act-2".to_owned(),
            at: CLOCK_SECS - 3_600,
            actor: "operator".to_owned(),
            action: "network.create".to_owned(),
            resource: "sandbox-net".to_owned(),
        },
    ]
}
