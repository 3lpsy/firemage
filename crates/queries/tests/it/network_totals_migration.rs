use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::vm_runs;
use firemage_wire::NetworkEventFilter;
use sea_orm::{ConnectionTrait, Database, EntityTrait, Statement};

/// A run recorded before m020 reads as zero network totals after it, and m019's empty
/// events table answers reads for that run without rows.
#[tokio::test]
async fn existing_runs_gain_zero_network_totals_and_an_empty_event_scope() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(19)).await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let (vm, run) = (
        "11111111-2222-4333-8444-555555555555",
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
    );
    // Test-only raw insert: the ORM model already carries the columns m020 adds.
    db.execute_raw(Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO vm_runs (id, vm_id, owner_id, number, state, started_at, disk_bytes) \
         VALUES (?, ?, ?, 1, 'stopped', 1000, 4096)",
        [run.into(), vm.into(), owner.clone().into()],
    ))
    .await
    .unwrap();
    Migrator::up(&db, None).await.unwrap();
    let stored = vm_runs::Entity::find_by_id(run)
        .one(&db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (stored.disk_bytes, stored.network_rows, stored.network_bytes),
        (4096, 0, 0)
    );
    assert_eq!(firemage_queries::run_view(stored).network_rows, 0);
    let filter = NetworkEventFilter {
        run: Some(run.into()),
        ..Default::default()
    };
    let events = firemage_queries::network_events(&db, &owner, vm, &filter)
        .await
        .unwrap();
    assert_eq!((events.total, events.events.len()), (0, 0));
    assert_eq!(
        firemage_queries::count_events_in_scope(&db, &owner, vm, Some(run))
            .await
            .unwrap(),
        0
    );
}
