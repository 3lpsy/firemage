use firemage_migrations::{Migrator, MigratorTrait};
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, Database, DatabaseConnection, DbBackend, Set, Statement,
};
use serde_json::{Value, json};

async fn old_database() -> (DatabaseConnection, String, String, String, String) {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_raw(Statement::from_string(
        DbBackend::Sqlite,
        "PRAGMA foreign_keys = ON",
    ))
    .await
    .unwrap();
    Migrator::up(&db, Some(24)).await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    // Schema 24 predates Secret sources; seed its compatible proxy model without current graph queries.
    let proxy = firemage_orm::upstream_proxies::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        owner_id: Set(owner.clone()),
        alias: Set("corporate".into()),
        revision: Set(1),
        spec: Set(json!({"url":"http://proxy.example:3128","dns":"proxy"}).to_string()),
        ca_secret: Set(None),
    }
    .insert(&db)
    .await
    .unwrap()
    .id;
    let id = uuid::Uuid::new_v4().to_string();
    let spec = json!({"inherit_upstream":false,"http":{"rules":[{"host":"example.com"},{"action":"deny","host":"denied.example.com"}]},
        "tunnels":[{"name":"db","listen_port":5432,"target_host":"db.example.com","target_port":5432}]}).to_string();
    db.execute_raw(Statement::from_sql_and_values(DbBackend::Sqlite,
        "INSERT INTO egress_policies(id, owner_id, alias, revision, spec, upstream_proxy_id) VALUES (?, ?, ?, ?, ?, ?)",
        [id.clone().into(), owner.clone().into(), "policy".into(), 7_i64.into(), spec.into(), proxy.clone().into()])).await.unwrap();
    let vm = legacy_vm(
        &db,
        &owner,
        "machine",
        json!({"name":"machine","egress_policy":id}),
    )
    .await;
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO vm_egress_policies(vm_id, owner_id, policy_id) VALUES (?, ?, ?)",
        [vm.clone().into(), owner.clone().into(), id.clone().into()],
    ))
    .await
    .unwrap();
    (db, owner, proxy, id, vm)
}

#[tokio::test]
async fn per_rule_upgrade_preserves_populated_bindings_and_restrictive_references() {
    let (db, owner, proxy, policy, vm) = old_database().await;
    Migrator::up(&db, None).await.unwrap();
    let row = super::super::egress_policy(&db, &owner, &policy)
        .await
        .unwrap();
    assert_eq!(row.revision, 7);
    let definition: firemage_wire::EgressPolicy = serde_json::from_str(&row.spec).unwrap();
    assert_eq!(
        definition.proxy_references(),
        std::collections::BTreeSet::from([proxy.as_str()])
    );
    assert!(
        definition.http.as_ref().unwrap().rules[1]
            .upstream
            .is_none()
    );
    assert!(matches!(
        definition.tunnels[0].upstream,
        Some(firemage_wire::UpstreamRoute::Proxy { .. })
    ));
    assert_eq!(
        super::super::proxy_vms(&db, &owner, &proxy).await.unwrap()[0].id,
        vm
    );
    assert!(
        super::super::delete_upstream_proxy(&db, &owner, &proxy)
            .await
            .is_err()
    );
    assert!(
        db.query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA foreign_key_check"
        ))
        .await
        .unwrap()
        .is_empty()
    );
    let columns = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA table_info(egress_policies)",
        ))
        .await
        .unwrap();
    assert!(
        !columns
            .iter()
            .any(|row| row.try_get::<String>("", "name").unwrap() == "upstream_proxy_id")
    );
    crate::delete_vm(&db, &owner, &vm).await.unwrap();
    super::super::delete_egress_policy(&db, &owner, &policy)
        .await
        .unwrap();
    super::super::delete_upstream_proxy(&db, &owner, &proxy)
        .await
        .unwrap();
}

#[tokio::test]
async fn failed_per_rule_upgrade_rolls_back_policy_rewrite_and_schema() {
    let (db, owner, _proxy, policy, vm) = old_database().await;
    let before = super::super::egress_policy(&db, &owner, &policy)
        .await
        .unwrap();
    // Fail after the policy rewrite, while migrating a malformed stored inline VM policy.
    let malformed =
        json!({"name":"machine","egress_policy":policy,"egress":{"http":{"rules":"invalid"}}});
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "UPDATE vms SET spec = ? WHERE id = ?",
        [malformed.to_string().into(), vm.clone().into()],
    ))
    .await
    .unwrap();
    assert!(Migrator::up(&db, None).await.is_err());
    assert_eq!(
        super::super::egress_policy(&db, &owner, &policy)
            .await
            .unwrap()
            .spec,
        before.spec
    );
    let binding = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT policy_id FROM vm_egress_policies WHERE vm_id = ?",
            [vm.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(binding.try_get::<String>("", "policy_id").unwrap(), policy);
    let tables = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table'",
        ))
        .await
        .unwrap();
    assert!(
        !tables
            .iter()
            .any(|row| row.try_get::<String>("", "name").unwrap() == "egress_policy_proxies")
    );
    assert!(
        db.query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA foreign_key_check"
        ))
        .await
        .unwrap()
        .is_empty()
    );
}

#[tokio::test]
async fn legacy_direct_default_and_inline_routes_keep_their_meaning() {
    let (db, owner, _proxy, policy, _vm) = old_database().await;
    let legacy = json!({"inherit_upstream":false,"http":{"rules":[{"host":"example.com"}]}});
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "UPDATE egress_policies SET spec = ?, upstream_proxy_id = NULL WHERE id = ?",
        [legacy.to_string().into(), policy.clone().into()],
    ))
    .await
    .unwrap();
    let mut vms = Vec::new();
    for (name, egress) in [
        (
            "default",
            json!({"http":{"rules":[{"host":"example.com"}]}}),
        ),
        (
            "inline",
            json!({"inherit_upstream":false,"upstream":{"url":"http://inline.example:3128"},"http":{"rules":[{"host":"example.com"}]}}),
        ),
    ] {
        vms.push(legacy_vm(&db, &owner, name, json!({"name":name,"egress":egress})).await);
    }
    Migrator::up(&db, None).await.unwrap();
    let policy: Value = serde_json::from_str(
        &super::super::egress_policy(&db, &owner, &policy)
            .await
            .unwrap()
            .spec,
    )
    .unwrap();
    assert_eq!(policy["http"]["rules"][0]["upstream"]["mode"], "direct");
    for (id, mode) in vms.iter().zip(["default", "inline"]) {
        let vm: Value =
            serde_json::from_str(&crate::vm(&db, &owner, id).await.unwrap().spec).unwrap();
        assert_eq!(vm["egress"]["http"]["rules"][0]["upstream"]["mode"], mode);
        assert!(vm["egress"].get("inherit_upstream").is_none());
    }
}

#[tokio::test]
async fn malformed_stored_rule_aborts_upgrade_before_route_changes_commit() {
    let (db, owner, _proxy, policy, _vm) = old_database().await;
    for rule in [
        json!({"host":"example.com","action":"maybe"}),
        json!({"host":42}),
    ] {
        let spec = json!({"inherit_upstream":false,"http":{"rules":[rule]}}).to_string();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "UPDATE egress_policies SET spec = ? WHERE id = ?",
            [spec.clone().into(), policy.clone().into()],
        ))
        .await
        .unwrap();
        assert!(Migrator::up(&db, None).await.is_err());
        assert_eq!(
            super::super::egress_policy(&db, &owner, &policy)
                .await
                .unwrap()
                .spec,
            spec
        );
    }
}

// The current ORM binding includes position, which does not exist in this historical schema.
async fn legacy_vm(db: &DatabaseConnection, owner: &str, name: &str, spec: Value) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO vms(id, owner_id, name, spec, state, socket) VALUES (?, ?, ?, ?, ?, ?)",
        [
            id.clone().into(),
            owner.into(),
            name.into(),
            spec.to_string().into(),
            "defined".into(),
            format!("/tmp/{name}.sock").into(),
        ],
    ))
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn ordered_attachment_upgrade_rebuilds_positions_and_rejects_malformed_lists_atomically() {
    let (db, owner, _proxy, policy, vm) = old_database().await;
    Migrator::up(&db, Some(13)).await.unwrap();
    let before = crate::vm(&db, &owner, &vm).await.unwrap().spec;
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "UPDATE vms SET spec = ? WHERE id = ?",
        [
            json!({"name":"machine","egress_policies":"invalid"})
                .to_string()
                .into(),
            vm.clone().into(),
        ],
    ))
    .await
    .unwrap();
    assert!(Migrator::up(&db, Some(1)).await.is_err());
    let old = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT policy_id FROM vm_egress_policies WHERE vm_id = ?",
            [vm.clone().into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.try_get::<String>("", "policy_id").unwrap(), policy);
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "UPDATE vms SET spec = ? WHERE id = ?",
        [before.into(), vm.clone().into()],
    ))
    .await
    .unwrap();
    Migrator::up(&db, Some(1)).await.unwrap();
    let spec: Value =
        serde_json::from_str(&crate::vm(&db, &owner, &vm).await.unwrap().spec).unwrap();
    assert_eq!(spec["egress_policies"], json!([policy]));
    assert!(spec.get("egress_policy").is_none());
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT position FROM vm_egress_policies WHERE vm_id = ?",
            [vm.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i32>("", "position").unwrap(), 0);
}
