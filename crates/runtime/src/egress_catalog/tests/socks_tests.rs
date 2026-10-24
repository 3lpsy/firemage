use super::{fixture, spec};
use firemage_wire::{EgressPolicyInput, EgressPolicyUpdate};
use serde_json::json;

fn policy() -> EgressPolicyInput {
    serde_json::from_value(json!({"alias":"socks", "policy":{"socks":[{
        "transport":"tcp", "destination":{"kind":"host","host":"api.example.com"},
        "ports":{"first":443,"last":443}, "connection":{"route":{"mode":"direct"}}
    }]}}))
    .unwrap()
}

#[tokio::test]
async fn attached_socks_rules_drive_listener_status_and_guest_seed() {
    let (_directory, runtime, owner) = fixture().await;
    let mut input = policy();
    let stored = runtime
        .create_egress_policy(&owner, input.clone())
        .await
        .unwrap();
    let mut spec = spec("socks", "10.42.0.2");
    spec.egress_policies = vec![stored.id.clone()].into();
    let vm = runtime.define(&owner, spec.clone()).await.unwrap();
    assert!(vm.spec.socks_listener.is_none());
    let status = runtime
        .egress_status(&owner, &vm.id)
        .await
        .unwrap()
        .socks
        .unwrap();
    assert_eq!(status.configured.port, 1080);
    assert!(status.tcp_enabled);
    assert!(!status.udp_enabled);
    let files = runtime.seed_files(&owner, &vm.spec).await.unwrap();
    let metadata = files
        .iter()
        .find(|file| file.path == "firemage/socks.json")
        .unwrap();
    let metadata: serde_json::Value = serde_json::from_str(&metadata.content).unwrap();
    assert_eq!(
        metadata,
        json!({"endpoint":"socks5h://10.42.0.1:1080","tcp":true,"udp":false})
    );
    assert!(files.iter().any(|file| {
        file.path == "firemage/environment.sh"
            && file
                .content
                .contains("export FIREMAGE_SOCKS5_PROXY='socks5h://10.42.0.1:1080'")
    }));

    // Proposed catalog edits and saved revisions use the same listener composition.
    input.policy.socks[0].action = firemage_wire::RuleAction::Deny;
    input.policy.socks[0].connection = None;
    let mut proposed = stored.clone();
    proposed.spec = serde_json::to_string(&input.policy).unwrap();
    let composed = runtime
        .compose_egress(&owner, &spec, Some(&proposed), None, true)
        .await
        .unwrap()
        .unwrap();
    assert!(composed.socks_listener.is_none());
    assert!(composed.ports().is_empty());
    runtime
        .update_egress_policy(
            &owner,
            &stored.id,
            EgressPolicyUpdate {
                revision: stored.revision as u64,
                input,
            },
        )
        .await
        .unwrap();
    assert!(
        runtime
            .egress_status(&owner, &vm.id)
            .await
            .unwrap()
            .socks
            .is_none()
    );
    let files = runtime.seed_files(&owner, &spec).await.unwrap();
    assert!(!files.iter().any(|file| file.path == "firemage/socks.json"));
    assert!(
        !files
            .iter()
            .any(|file| file.content.contains("FIREMAGE_SOCKS5_PROXY"))
    );
}

#[tokio::test]
async fn legacy_socks_limits_survive_policy_transport_changes_and_detachment() {
    let (_directory, runtime, owner) = fixture().await;
    let mut input = policy();
    input.policy.socks[0].transport = firemage_wire::SocksTransport::Udp;
    let stored = runtime.create_egress_policy(&owner, input).await.unwrap();
    let mut spec = spec("legacy-socks", "10.42.0.2");
    spec.egress_policies = vec![stored.id.clone()].into();
    let mut listener = firemage_wire::SocksListener {
        port: 1081,
        tcp: true,
        ..Default::default()
    };
    listener.limits.connections = 12;
    spec.socks_listener = Some(listener);
    let vm = runtime.define(&owner, spec.clone()).await.unwrap();
    let status = runtime
        .egress_status(&owner, &vm.id)
        .await
        .unwrap()
        .socks
        .unwrap();
    assert_eq!(status.configured.port, 1081);
    assert_eq!(status.configured.limits.connections, 12);
    assert!(!status.tcp_enabled);
    assert!(status.udp_enabled);
    runtime
        .assign_egress_policy(&owner, &vm.id, None)
        .await
        .unwrap();
    assert!(
        runtime
            .egress_status(&owner, &vm.id)
            .await
            .unwrap()
            .socks
            .is_none()
    );
    spec.egress_policies = Default::default();
    assert!(
        !runtime
            .seed_files(&owner, &spec)
            .await
            .unwrap()
            .iter()
            .any(|file| file.path == "firemage/socks.json")
    );
}

#[tokio::test]
async fn automatic_socks_listener_rejects_port_conflicts_and_foreign_policies() {
    let (_directory, runtime, owner) = fixture().await;
    let mut input = policy();
    input.policy.http = Some(serde_json::from_value(json!({"port":3128})).unwrap());
    let stored = runtime.create_egress_policy(&owner, input).await.unwrap();
    let mut spec = spec("conflict", "10.42.0.2");
    spec.egress_policies = vec![stored.id].into();
    spec.egress_http_port = 1080;
    assert!(
        runtime
            .define(&owner, spec.clone())
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("unique")
    );
    assert!(
        runtime
            .compose_egress("another-owner", &spec, None, None, false)
            .await
            .is_err()
    );
}
