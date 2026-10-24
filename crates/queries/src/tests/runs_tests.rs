use super::*;
use firemage_wire::RunState;
use serde_json::json;

async fn fixture() -> (DatabaseConnection, String, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = crate::insert_vm(
        &db,
        &owner,
        "job",
        json!({"name":"job","kind":"job"}).to_string(),
        "/tmp/job.sock".into(),
    )
    .await
    .unwrap()
    .id;
    (db, owner, other, vm)
}

#[tokio::test]
async fn run_numbers_survive_deletion_of_newest_and_all_history() {
    let (db, owner, other, vm) = fixture().await;
    let first = insert_run(&db, &owner, &vm, None).await.unwrap();
    let second = insert_run(&db, &owner, &vm, None).await.unwrap();
    for run in [&first, &second] {
        set_run_state(
            &db,
            run.clone(),
            RunState::Stopped,
            None,
            Some(0),
            Some(1),
            None,
        )
        .await
        .unwrap();
    }
    crate::delete_run_records(&db, &owner, &vm, &second.id)
        .await
        .unwrap();
    assert!(insert_run(&db, &other, &vm, None).await.is_err());
    let third = insert_run(&db, &owner, &vm, None).await.unwrap();
    assert_eq!(third.number, 3);
    assert_ne!(third.id, second.id);
    crate::delete_vm_runs(&db, &owner, &vm).await.unwrap();
    assert!(runs(&db, &owner, &vm).await.unwrap().is_empty());
    let fourth = insert_run(&db, &owner, &vm, None).await.unwrap();
    assert_eq!(fourth.number, 4);
}

#[tokio::test]
async fn run_sequence_migration_preserves_existing_numbers_and_rejects_overflow() {
    use firemage_migrations::{Migrator, MigratorTrait};
    let (db, owner, _, vm) = fixture().await;
    let run = insert_run(&db, &owner, &vm, None).await.unwrap();
    let mut old: vm_runs::ActiveModel = run.into();
    old.number = Set(17);
    old.update(&db).await.unwrap();
    let migrations = Migrator::migrations();
    let index = migrations
        .iter()
        .position(|migration| migration.name() == "m046_vm_run_sequence")
        .unwrap();
    Migrator::down(&db, Some((migrations.len() - index) as u32))
        .await
        .unwrap();
    Migrator::up(&db, None).await.unwrap();
    let next = insert_run(&db, &owner, &vm, None).await.unwrap();
    assert_eq!(next.number, 18);
    crate::delete_vm_runs(&db, &owner, &vm).await.unwrap();
    assert_eq!(insert_run(&db, &owner, &vm, None).await.unwrap().number, 19);

    use firemage_orm::vm_run_sequence as sequence;
    sequence::Entity::update_many()
        .col_expr(
            sequence::Column::Number,
            sea_orm::sea_query::Expr::value(i32::MAX),
        )
        .filter(sequence::Column::VmId.eq(&vm))
        .exec(&db)
        .await
        .unwrap();
    assert!(
        insert_run(&db, &owner, &vm, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("run number limit")
    );
    assert_eq!(runs(&db, &owner, &vm).await.unwrap().len(), 1);
}

#[tokio::test]
async fn runs_number_monotonically_and_resolve_only_by_owner_and_vm() {
    let (db, owner, other, vm) = fixture().await;
    let first = insert_run(&db, &owner, &vm, None).await.unwrap();
    let second = insert_run(&db, &owner, &vm, Some(json!({"vcpus":2}).to_string()))
        .await
        .unwrap();
    assert_eq!((first.number, second.number), (1, 2));
    assert!(
        insert_run(&db, &owner, &vm, Some("{\"bogus\":1}".into()))
            .await
            .is_err()
    );
    let listed = runs(&db, &owner, &vm).await.unwrap();
    assert_eq!(listed.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(run(&db, &owner, &vm, &first.id).await.unwrap().id, first.id);
    let missing = run(&db, &other, &vm, &first.id).await.unwrap_err();
    assert!(missing.is::<crate::NotFound>());
    let other_vm = crate::insert_vm(
        &db,
        &owner,
        "other",
        json!({"name":"other"}).to_string(),
        "/tmp/other.sock".into(),
    )
    .await
    .unwrap();
    assert!(run(&db, &owner, &other_vm.id, &first.id).await.is_err());
    assert!(run(&db, &owner, &vm, "not-a-run-id").await.is_err());
    assert_eq!(
        active_run(&db, &owner, &vm).await.unwrap().unwrap().id,
        second.id
    );
    let finished = set_run_state(
        &db,
        second,
        RunState::Stopped,
        None,
        Some(7),
        Some(crate::now()),
        Some(4096),
    )
    .await
    .unwrap();
    assert_eq!((finished.exit_code, finished.disk_bytes), (Some(7), 4096));
    set_run_state(
        &db,
        first.clone(),
        RunState::Failed,
        Some("boom".into()),
        None,
        Some(crate::now()),
        None,
    )
    .await
    .unwrap();
    assert!(active_run(&db, &owner, &vm).await.unwrap().is_none());
    let view = run_view(finished);
    assert_eq!((view.number, view.state), (2, RunState::Stopped));
    assert_eq!(view.overrides.unwrap().vcpus, Some(2));
}

#[tokio::test]
async fn run_deletion_ignores_ids_of_another_vm_or_owner() {
    let (db, owner, other, vm) = fixture().await;
    let mine = insert_run(&db, &owner, &vm, None).await.unwrap();
    let other_vm = crate::insert_vm(
        &db,
        &owner,
        "other",
        json!({"name":"other"}).to_string(),
        "/tmp/other.sock".into(),
    )
    .await
    .unwrap();
    let theirs = insert_run(&db, &owner, &other_vm.id, None).await.unwrap();
    assert_eq!(
        crate::delete_run_records(&db, &other, &vm, &mine.id)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        crate::delete_run_records(&db, &owner, &vm, &theirs.id)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        crate::delete_run_records(&db, &owner, &vm, &mine.id)
            .await
            .unwrap(),
        1
    );
    assert!(run(&db, &owner, &other_vm.id, &theirs.id).await.is_ok());
    delete_vm_runs(&db, &owner, &other_vm.id).await.unwrap();
    assert!(runs(&db, &owner, &other_vm.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_vm_removes_its_runs_and_events_with_the_row() {
    let (db, owner, other, vm) = fixture().await;
    insert_run(&db, &owner, &vm, None).await.unwrap();
    let event: firemage_wire::NetworkEvent = serde_json::from_value(json!({
        "id":0, "at":1, "kind":"flow", "verdict":"allowed", "bytes_in":0, "bytes_out":0
    }))
    .unwrap();
    let row = crate::event_row(&owner, &vm, None, &event).unwrap();
    crate::insert_events(&db, vec![row]).await.unwrap();
    crate::delete_vm(&db, &other, &vm).await.unwrap();
    assert_eq!(runs(&db, &owner, &vm).await.unwrap().len(), 1);
    crate::delete_vm(&db, &owner, &vm).await.unwrap();
    assert!(crate::vm(&db, &owner, &vm).await.is_err());
    assert!(runs(&db, &owner, &vm).await.unwrap().is_empty());
    assert_eq!(
        crate::count_events_in_scope(&db, &owner, &vm, None)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn effective_monitoring_survives_default_changes_and_keeps_start_overrides() {
    let (db, owner, other, vm) = fixture().await;
    let first = insert_run(&db, &owner, &vm, None).await.unwrap();
    let first = set_run_state(&db, first, RunState::Stopped, None, None, Some(1), None)
        .await
        .unwrap();
    let overrides = json!({"monitoring":{"network":true,"level":"metadata"}}).to_string();
    let active = insert_run(&db, &owner, &vm, Some(overrides.clone()))
        .await
        .unwrap();
    let pcap = firemage_wire::MonitoringSpec {
        network: true,
        level: firemage_wire::MonitoringLevel::Pcap,
    };
    assert!(
        crate::set_active_run_monitoring(&db, &other, &vm, &pcap)
            .await
            .is_err()
    );
    let row = crate::vm(&db, &owner, &vm).await.unwrap();
    let mut spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec).unwrap();
    spec.monitoring = pcap.clone();
    crate::update_vm_spec_live(
        &db,
        row,
        spec.name.clone(),
        serde_json::to_string(&spec).unwrap(),
    )
    .await
    .unwrap();
    assert!(
        crate::run_monitoring(&run(&db, &owner, &vm, &first.id).await.unwrap())
            .unwrap()
            .is_off()
    );
    let active = run(&db, &owner, &vm, &active.id).await.unwrap();
    assert_eq!(crate::run_monitoring(&active).unwrap(), pcap);
    assert_eq!(active.overrides, Some(overrides));
    assert_eq!(
        crate::run_monitoring(&insert_run(&db, &owner, &vm, None).await.unwrap()).unwrap(),
        pcap
    );
}

#[tokio::test]
async fn monitoring_backfill_is_transactional_idempotent_and_blocks_default_edits() {
    let (db, owner, _, vm) = fixture().await;
    let default = insert_run(&db, &owner, &vm, None).await.unwrap();
    let explicit = insert_run(
        &db,
        &owner,
        &vm,
        Some(json!({"monitoring":{"network":true,"level":"pcap"}}).to_string()),
    )
    .await
    .unwrap();
    vm_runs::Entity::update_many()
        .col_expr(
            vm_runs::Column::EffectiveMonitoring,
            sea_orm::sea_query::Expr::value(Option::<String>::None),
        )
        .exec(&db)
        .await
        .unwrap();
    let pcap = firemage_wire::MonitoringSpec {
        network: true,
        level: firemage_wire::MonitoringLevel::Pcap,
    };
    assert!(
        crate::set_active_run_monitoring(&db, &owner, &vm, &pcap)
            .await
            .is_err()
    );
    let mut damaged: vm_runs::ActiveModel = explicit.clone().into();
    damaged.overrides = Set(Some("{broken".into()));
    damaged.update(&db).await.unwrap();
    assert!(crate::backfill_run_monitoring(&db).await.is_err());
    assert!(
        runs(&db, &owner, &vm)
            .await
            .unwrap()
            .iter()
            .all(|run| run.effective_monitoring.is_none())
    );
    let mut repaired: vm_runs::ActiveModel = explicit.clone().into();
    repaired.overrides = Set(explicit.overrides.clone());
    repaired.update(&db).await.unwrap();
    crate::backfill_run_monitoring(&db).await.unwrap();
    crate::backfill_run_monitoring(&db).await.unwrap();
    assert!(
        crate::run_monitoring(&run(&db, &owner, &vm, &default.id).await.unwrap())
            .unwrap()
            .is_off()
    );
    assert_eq!(
        crate::run_monitoring(&run(&db, &owner, &vm, &explicit.id).await.unwrap()).unwrap(),
        pcap
    );
}

#[tokio::test]
async fn explicit_monitoring_update_replaces_run_override_when_default_did_not_change() {
    let (db, owner, _, vm) = fixture().await;
    let overrides = json!({"monitoring":{"network":true,"level":"pcap"}}).to_string();
    let active = insert_run(&db, &owner, &vm, Some(overrides.clone()))
        .await
        .unwrap();
    let row = crate::vm(&db, &owner, &vm).await.unwrap();
    let row = crate::update_vm_spec_live(&db, row.clone(), "rename".into(), row.spec)
        .await
        .unwrap();
    assert!(
        !crate::run_monitoring(&run(&db, &owner, &vm, &active.id).await.unwrap())
            .unwrap()
            .is_off()
    );
    crate::update_vm_spec_monitoring_live(&db, row.clone(), row.name.clone(), row.spec)
        .await
        .unwrap();
    let active = run(&db, &owner, &vm, &active.id).await.unwrap();
    assert!(crate::run_monitoring(&active).unwrap().is_off());
    assert_eq!(active.overrides, Some(overrides));
}
