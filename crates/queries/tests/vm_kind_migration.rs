use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::vms;
use sea_orm::{ActiveModelTrait, Database, DatabaseConnection, EntityTrait, Set};
use serde_json::{Value, json};

async fn vm(db: &DatabaseConnection, owner: &str, spec: Value) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    vms::ActiveModel {
        id: Set(id.clone()),
        owner_id: Set(owner.into()),
        name: Set("guest".into()),
        spec: Set(spec.to_string()),
        state: Set("stopped".into()),
        error: Set(None),
        socket: Set(format!("/tmp/{id}.sock")),
        pid: Set(None),
        process_start: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    id
}
async fn spec(db: &DatabaseConnection, id: &str) -> Value {
    serde_json::from_str(
        &vms::Entity::find_by_id(id)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .spec,
    )
    .unwrap()
}

#[tokio::test]
async fn upgrade_stores_an_explicit_kind_for_every_spec_shape_and_downgrade_restores_modes() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(17)).await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    let keep_alive = vm(
        &db,
        &owner,
        json!({"name":"a","rootfs":oci,"workload":{"mode":"keep-alive","command":["/bin/sh"]}}),
    )
    .await;
    let one_shot = vm(
        &db,
        &owner,
        json!({"name":"b","rootfs":oci,"workload":{"mode":"one-shot"}}),
    )
    .await;
    let oci_plain = vm(
        &db,
        &owner,
        json!({"name":"c","rootfs":oci,"userdata":"keep"}),
    )
    .await;
    let byo = vm(
        &db,
        &owner,
        json!({"name":"d","rootfs":{"kind":"local","path":"/disk"}}),
    )
    .await;
    let external = vm(
        &db,
        &owner,
        json!({"name":"e","rootfs":oci,"socket":"/run/fc.sock","security":{"mode":"external"}}),
    )
    .await;
    Migrator::up(&db, None).await.unwrap();
    let upgraded = spec(&db, &keep_alive).await;
    assert_eq!(upgraded["kind"], "persistent");
    assert_eq!(upgraded["workload"], json!({"command":["/bin/sh"]}));
    let upgraded = spec(&db, &one_shot).await;
    assert_eq!(upgraded["kind"], "job");
    assert!(upgraded.get("workload").is_none());
    let upgraded = spec(&db, &oci_plain).await;
    assert_eq!(upgraded["kind"], "job");
    assert_eq!(upgraded["userdata"], "keep");
    assert_eq!(spec(&db, &byo).await["kind"], "persistent");
    assert_eq!(spec(&db, &external).await["kind"], "persistent");
    for id in [&keep_alive, &one_shot, &oci_plain, &byo] {
        let parsed: firemage_wire::VmSpec = serde_json::from_value(spec(&db, id).await).unwrap();
        parsed.validate().unwrap();
    }
    // Roll back through the later network monitoring migrations to reach m018's down.
    Migrator::down(&db, Some(3)).await.unwrap();
    let restored = spec(&db, &keep_alive).await;
    assert!(restored.get("kind").is_none());
    assert_eq!(restored["workload"]["mode"], "keep-alive");
    assert_eq!(spec(&db, &oci_plain).await["workload"]["mode"], "one-shot");
    assert!(spec(&db, &byo).await.get("workload").is_none());
}
