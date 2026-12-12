use crate::Runtime;
use firemage_wire::NetworkSpec;
use serde_json::json;

fn spec(name: &str, gateway: &str) -> NetworkSpec {
    serde_json::from_value(json!({"name":name,"subnet":"10.9.0.0/29","gateway":gateway})).unwrap()
}

#[tokio::test]
async fn networks_are_owner_scoped_and_allow_only_compatible_edits_while_referenced() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let alice = firemage_queries::add_user(&db, "alice".into(), None, true, None)
        .await
        .unwrap();
    let bob = firemage_queries::add_user(&db, "bob".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let net = runtime
        .create_network(&alice.id, spec("lan", "10.9.0.1"))
        .await
        .unwrap();
    assert!(
        runtime
            .create_network(&bob.id, spec("lan", "10.9.0.1"))
            .await
            .is_err(),
        "network names are global"
    );
    assert_eq!(runtime.networks(None).await.unwrap().len(), 1);
    assert!(runtime.networks(Some(&bob.id)).await.unwrap().is_empty());
    assert!(runtime.network(Some(&bob.id), "lan").await.is_err());
    assert_eq!(runtime.network(None, &net.id).await.unwrap().id, net.id);
    assert_eq!(
        runtime.network(Some(&alice.id), "lan").await.unwrap().id,
        net.id
    );
    let vm = runtime
        .define(
            &alice.id,
            serde_json::from_value(json!({"name":"vm","network":{"network":"lan","address":"10.9.0.2","mac":"02:00:00:00:00:01"}})).unwrap(),
        )
        .await
        .unwrap();
    // List and get count the attached VMs the caller may see.
    assert_eq!(
        runtime.networks(Some(&alice.id)).await.unwrap()[0].vm_count,
        Some(1)
    );
    assert_eq!(
        runtime.network(None, "lan").await.unwrap().vm_count,
        Some(1)
    );
    // A rename keeps the reference valid; changing the gateway does not.
    runtime
        .update_network(&alice.id, "lan", spec("lan2", "10.9.0.1"))
        .await
        .unwrap();
    let mut policy = spec("lan2", "10.9.0.1");
    policy.policy = firemage_wire::NetworkPolicy::HostOnly {
        address6: None,
        address: Some("10.9.0.1".parse().unwrap()),
    };
    let updated = runtime
        .update_network(&alice.id, &net.id, policy)
        .await
        .unwrap();
    assert_eq!(updated.id, net.id);
    assert_eq!(
        firemage_queries::vm(&runtime.db, &alice.id, &vm.id)
            .await
            .unwrap()
            .state,
        "defined"
    );
    let row = firemage_queries::vm(&runtime.db, &alice.id, &vm.id)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, "starting", None, None)
        .await
        .unwrap();
    let mut renamed = updated.spec;
    renamed.name = "lan3".into();
    runtime
        .update_network(&alice.id, &net.id, renamed.clone())
        .await
        .unwrap();
    assert_eq!(
        firemage_queries::vm(&runtime.db, &alice.id, &vm.id)
            .await
            .unwrap()
            .state,
        "starting"
    );
    // A rename follows the 0.23 alias rule.
    renamed.name = "lan_3".into();
    let error = runtime
        .update_network(&alice.id, &net.id, renamed.clone())
        .await
        .unwrap_err();
    assert!(
        error.to_string().starts_with("network name must be"),
        "{error}"
    );
    renamed.name = "lan2".into();
    runtime
        .update_network(&alice.id, &net.id, renamed)
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &alice.id, &vm.id)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, "defined", None, None)
        .await
        .unwrap();
    let error = runtime
        .update_network(&alice.id, "lan2", spec("lan2", "10.9.0.3"))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("referenced by a VM"), "{error}");
    assert!(runtime.delete_network(&alice.id, "lan2").await.is_err());
    runtime.delete(&alice.id, &vm.id).await.unwrap();
    runtime.delete_network(&alice.id, "lan2").await.unwrap();
    assert!(runtime.networks(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn gateways_never_take_a_vm_address() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "alice".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    runtime
        .create_network(&owner.id, spec("a", "10.9.0.1"))
        .await
        .unwrap();
    runtime
        .define(
            &owner.id,
            serde_json::from_value(json!({"name":"vm","network":{"network":"a","address":"10.9.0.2","mac":"02:00:00:00:00:01"}})).unwrap(),
        )
        .await
        .unwrap();
    // A second network may reuse the subnet and gateway, never a VM's address.
    runtime
        .create_network(&owner.id, spec("b", "10.9.0.1"))
        .await
        .unwrap();
    let error = runtime
        .create_network(&owner.id, spec("c", "10.9.0.2"))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("assigned to VM vm"), "{error}");
    let error = runtime
        .update_network(&owner.id, "b", spec("b", "10.9.0.2"))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("assigned to VM vm"), "{error}");
}

#[test]
fn a_refused_fence_spares_the_vmm_only_as_its_policy_says() {
    use super::fence::{Spare, is_spared};
    let busy = || anyhow::anyhow!("timed out").context(firemage_network::HostUnavailable::Lock);
    let refused = anyhow::anyhow!("nft failed");
    assert!(is_spared(Spare::LockBusy, [&busy(), &busy()]));
    assert!(!is_spared(Spare::Never, [&busy(), &busy()]));
    assert!(!is_spared(Spare::LockBusy, [&busy(), &refused]));
    assert!(is_spared(Spare::Always, [&refused, &refused]));
}
