use firemage_wire::{
    IdentityBinding, IdentityBindingInput, IdentityEvent, IdentityPurpose, IdentityRevision,
    IdentityStatus, IdentityUsage, ManagedIdentity, OutboundConnection, ServerTrust,
    SshBindingPolicy, SshTrustMode, TrustConfiguration, UnlockMode, VmIdentityBindings,
};

use super::session::{
    CLOCK_SECS, DEMO_BINDING_ID, DEMO_IDENTITY_ID, DEMO_IDENTITY_MANUAL_ID, DEMO_TRUST_ID,
    DEMO_TRUST_UNUSED_ID, DEMO_USER_ID, DEMO_VM_ID,
};

pub fn demo_identities() -> Vec<ManagedIdentity> {
    vec![
        ManagedIdentity {
            id: DEMO_IDENTITY_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            alias: "forge-deploy-ssh".to_owned(),
            description: "SSH key for cloning internal build repositories".to_owned(),
            purpose: IdentityPurpose::SshAuth,
            enabled: true,
            generation: 1,
            active: IdentityRevision {
                revision: 1,
                format_version: 1,
                algorithm: "ssh-ed25519".to_owned(),
                fingerprint: "SHA256:FixtureKeyFingerprint000000000000000000000000".to_owned(),
                public_key_digest:
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                unlock_mode: UnlockMode::Managed,
                created_at: CLOCK_SECS - 86_400,
                certificate: None,
                public_material: Vec::new(),
            },
            status: IdentityStatus::Ready,
            status_detail: None,
            vm_count: 1,
            last_used_at: Some(CLOCK_SECS - 300),
            reused_by: Vec::new(),
        },
        ManagedIdentity {
            id: DEMO_IDENTITY_MANUAL_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            alias: "release-signing-ssh".to_owned(),
            description: "Passphrase-protected key requiring explicit per-VM unlock".to_owned(),
            purpose: IdentityPurpose::SshAuth,
            enabled: true,
            generation: 1,
            active: IdentityRevision {
                revision: 1,
                format_version: 1,
                algorithm: "ssh-ed25519".to_owned(),
                fingerprint: "SHA256:FixtureManualKeyFingerprint000000000000000000".to_owned(),
                public_key_digest:
                    "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210".to_owned(),
                unlock_mode: UnlockMode::Manual,
                created_at: CLOCK_SECS - 43_200,
                certificate: None,
                public_material: Vec::new(),
            },
            status: IdentityStatus::Locked,
            status_detail: Some("Unlock this credential for a VM before use.".to_owned()),
            vm_count: 0,
            last_used_at: None,
            reused_by: Vec::new(),
        },
    ]
}

pub fn demo_server_trusts() -> Vec<ServerTrust> {
    vec![
        ServerTrust {
            id: DEMO_TRUST_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            alias: "git-example-host".to_owned(),
            description: "Pinned SSH host key for git.example.test".to_owned(),
            generation: 1,
            configuration: TrustConfiguration::Ssh {
                host: "git.example.test".to_owned(),
                port: 22,
                mode: SshTrustMode::Preapproved,
                upstream_proxy_id: None,
                connection: Some(OutboundConnection::direct()),
            },
            public_material: Vec::new(),
            fingerprints: vec!["SHA256:FixtureHostFingerprint00000000000000000000000".to_owned()],
            status: "verified".to_owned(),
            status_detail: None,
            enrolled_at: Some(CLOCK_SECS - 86_400),
            last_observed_at: Some(CLOCK_SECS - 300),
            observed_fingerprint: Some(
                "SHA256:FixtureHostFingerprint00000000000000000000000".to_owned(),
            ),
            binding_count: 1,
        },
        ServerTrust {
            id: DEMO_TRUST_UNUSED_ID.to_owned(),
            owner_id: DEMO_USER_ID.to_owned(),
            alias: "staging-git-host".to_owned(),
            description: "Unreferenced staging host trust ready for cleanup".to_owned(),
            generation: 1,
            configuration: TrustConfiguration::Ssh {
                host: "staging.git.example.test".to_owned(),
                port: 22,
                mode: SshTrustMode::Preapproved,
                upstream_proxy_id: None,
                connection: Some(OutboundConnection::direct()),
            },
            public_material: Vec::new(),
            fingerprints: vec!["SHA256:FixtureStagingFingerprint00000000000000000000".to_owned()],
            status: "verified".to_owned(),
            status_detail: None,
            enrolled_at: Some(CLOCK_SECS - 43_200),
            last_observed_at: None,
            observed_fingerprint: None,
            binding_count: 0,
        },
    ]
}

pub fn demo_identity_binding() -> IdentityBinding {
    IdentityBinding {
        id: DEMO_BINDING_ID.to_owned(),
        vm_id: DEMO_VM_ID.to_owned(),
        revision: 1,
        input: IdentityBindingInput {
            identity_id: DEMO_IDENTITY_ID.to_owned(),
            alias: "git-ssh".to_owned(),
            purpose: IdentityPurpose::SshAuth,
            enabled: true,
            ssh: Some(SshBindingPolicy {
                remote_users: vec!["git".to_owned()],
                trust_id: DEMO_TRUST_ID.to_owned(),
                require_host_bound: true,
            }),
            configure_git: false,
        },
        identity_alias: "forge-deploy-ssh".to_owned(),
        fingerprint: "SHA256:FixtureKeyFingerprint000000000000000000000000".to_owned(),
        status: IdentityStatus::Ready,
        status_detail: None,
        agent_socket: Some("/run/firemage/identities/git-ssh.sock".to_owned()),
        public_configuration: Some(
            "Host git.example.test\n  User git\n  IdentityAgent /run/firemage/identities/git-ssh.sock\n"
                .to_owned(),
        ),
        next_retry_at: None,
    }
}

pub fn demo_vm_identity_bindings() -> VmIdentityBindings {
    VmIdentityBindings {
        revision: 1,
        bindings: vec![demo_identity_binding()],
    }
}

pub fn demo_identity_usage() -> Vec<IdentityUsage> {
    vec![IdentityUsage {
        vm_id: DEMO_VM_ID.to_owned(),
        vm_name: "sandbox-worker".to_owned(),
        binding: demo_identity_binding(),
        same_key_opt_out: false,
    }]
}

pub fn demo_identity_events() -> Vec<IdentityEvent> {
    vec![IdentityEvent {
        id: "id-evt-1".to_owned(),
        occurred_at: CLOCK_SECS - 300,
        identity_id: Some(DEMO_IDENTITY_ID.to_owned()),
        identity_alias: Some("forge-deploy-ssh".to_owned()),
        vm_id: Some(DEMO_VM_ID.to_owned()),
        run_id: None,
        actor_id: Some(DEMO_USER_ID.to_owned()),
        purpose: Some(IdentityPurpose::SshAuth),
        generation: 1,
        action: "ssh.sign".to_owned(),
        outcome: "allowed".to_owned(),
        reason: "matched_host_bound_binding".to_owned(),
        message: "Signed host-bound SSH authentication challenge".to_owned(),
        fingerprint: Some("SHA256:FixtureKeyFingerprint000000000000000000000000".to_owned()),
        remote_user: Some("git".to_owned()),
        host_fingerprint: Some("SHA256:FixtureHostFingerprint00000000000000000000000".to_owned()),
        require_host_bound: Some(true),
        destination_verified: true,
        duration_ms: 9,
        repeated: 1,
    }]
}
