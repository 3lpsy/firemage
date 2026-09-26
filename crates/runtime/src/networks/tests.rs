use crate::Runtime;
use firemage_wire::NetworkSpec;
use serde_json::json;

fn spec(name: &str, gateway: &str) -> NetworkSpec {
    serde_json::from_value(json!({"name":name,"subnet":"10.9.0.0/29","gateway":gateway})).unwrap()
}

#[tokio::test]
async fn networks_are_owner_scoped_and_refuse_edits_while_referenced() {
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
    // A rename keeps the reference valid; changing the gateway does not.
    runtime
        .update_network(&alice.id, "lan", spec("lan2", "10.9.0.1"))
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
