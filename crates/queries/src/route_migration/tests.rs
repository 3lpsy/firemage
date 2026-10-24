use super::*;

#[tokio::test]
async fn migration_rolls_back_catalog_and_marker_when_a_planned_row_changed() {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let policy = crate::insert_egress_policy(
        &db,
        &owner,
        &serde_json::from_value(serde_json::json!({
            "alias":"test", "policy":{"http":{"rules":[]}}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let proxy = RouteMigrationProxy { id: uuid::Uuid::new_v4().to_string(), owner: owner.clone(),
        input: serde_json::from_value(serde_json::json!({"alias":"migrated", "proxy":{"url":"http://proxy.example.com:3128"}})).unwrap() };
    let changes = RouteMigrationChanges {
        snapshots: Vec::new(),
        proxies: vec![proxy],
        rows: vec![RouteMigrationRow {
            kind: RouteMigrationKind::Policy,
            id: policy.id.clone(),
            owner: owner.clone(),
            before: "changed".into(),
            after: policy.spec.clone(),
        }],
    };
    assert!(
        apply_route_migration(&db, &changes, &"a".repeat(64), &"b".repeat(64))
            .await
            .is_err()
    );
    assert!(outbound_migration(&db).await.unwrap().is_none());
    assert!(
        crate::upstream_proxies(&db, Some(&owner))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        crate::egress_policy(&db, &owner, &policy.id)
            .await
            .unwrap()
            .spec,
        policy.spec
    );
}

#[tokio::test]
async fn replay_keeps_proxy_identity_and_rejects_a_different_journal() {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let id = uuid::Uuid::new_v4().to_string();
    let changes = RouteMigrationChanges {
        snapshots: Vec::new(), proxies: vec![RouteMigrationProxy { id: id.clone(), owner: owner.clone(),
        input: serde_json::from_value(serde_json::json!({"alias":"migrated", "proxy":{"url":"http://proxy.example.com:3128"}})).unwrap() }], rows: Vec::new() };
    for _ in 0..2 {
        apply_route_migration(&db, &changes, &"a".repeat(64), &"b".repeat(64))
            .await
            .unwrap();
    }
    let proxies = crate::upstream_proxies(&db, Some(&owner)).await.unwrap();
    assert_eq!(proxies.len(), 1);
    assert_eq!(proxies[0].id, id);
    assert!(
        apply_route_migration(&db, &changes, &"c".repeat(64), &"b".repeat(64))
            .await
            .is_err()
    );
    assert!(!outbound_migration(&db).await.unwrap().unwrap().completed);
    complete_route_migration(&db, &"a".repeat(64), &"b".repeat(64))
        .await
        .unwrap();
    assert!(outbound_migration(&db).await.unwrap().unwrap().completed);
}
