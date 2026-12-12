use crate::Runtime;
use serde_json::json;

#[tokio::test]
async fn recovery_identity_checks_fresh_host_addresses_even_without_optional_features() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let network = firemage_queries::insert_network(
        &db,
        &owner,
        "host-collision",
        json!({"name":"host-collision","subnet":"127.0.0.0/8","gateway":"127.0.0.2"}).to_string(),
    )
    .await
    .unwrap();
    let spec: firemage_wire::VmSpec = serde_json::from_value(json!({"name":"featureless","network":{"network":network.id,"address":"127.0.0.1","mac":"02:00:00:00:00:11"}})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner,
        "featureless",
        serde_json::to_string(&spec).unwrap(),
        "/tmp/featureless.sock".into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let error = runtime
        .ensure_runtime_network_identity(&row, &spec)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("host interface"), "{error}");
    assert!(runtime.egress.get().is_none());
    assert!(runtime.netmon().capture(&row.id).is_none());
}

#[tokio::test]
async fn recovery_checks_current_owner_and_cross_family_database_reservations() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let network = firemage_queries::insert_network(&db, &owner, "dual", json!({"name":"dual","subnet":"10.247.91.0/24","gateway":"10.247.91.1","subnet6":"fd77:9911::/64","gateway6":"fd77:9911::1"}).to_string()).await.unwrap();
    let spec: firemage_wire::VmSpec = serde_json::from_value(json!({"name":"first","network":{"network":network.id,"address":"10.247.91.2","address6":"fd77:9911::2","mac":"02:00:00:00:00:11"}})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner,
        "first",
        serde_json::to_string(&spec).unwrap(),
        "/tmp/first.sock".into(),
    )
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
        .ensure_runtime_network_identity(&row, &spec)
        .await
        .unwrap();
    let mut collision = spec.clone();
    collision.name = "second".into();
    let attachment = collision.network.as_mut().unwrap();
    attachment.address = Some("10.247.91.3".parse().unwrap());
    attachment.mac = Some("02:00:00:00:00:12".into());
    firemage_queries::insert_vm(
        &runtime.db,
        &other,
        "second",
        serde_json::to_string(&collision).unwrap(),
        "/tmp/second.sock".into(),
    )
    .await
    .unwrap();
    assert!(
        runtime
            .ensure_runtime_network_identity(&row, &spec)
            .await
            .is_err()
    );
    let mut wrong_owner = row.clone();
    wrong_owner.owner_id = other;
    assert!(
        runtime
            .ensure_runtime_network_identity(&wrong_owner, &spec)
            .await
            .is_err()
    );
    runtime.mark_egress_pending(&row.id).unwrap();
    assert!(runtime.is_egress_recovery_pending(&row));
    let mut row = row;
    row.error = Some("VM network recovery failed; access is quarantined".into());
    std::fs::remove_file(runtime.egress_pending(&row.id)).unwrap();
    assert!(runtime.is_egress_recovery_pending(&row));
}

mod quarantine;
mod receipt;
