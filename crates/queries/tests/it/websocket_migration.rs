use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::network_events;
use sea_orm::{ConnectionTrait, Database, EntityTrait, Statement};

#[tokio::test]
async fn websocket_migration_preserves_legacy_http_rows() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(25)).await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = "11111111-2222-4333-8444-555555555555";
    // Test-only insertion uses the old schema, before the session column exists.
    db.execute_raw(Statement::from_sql_and_values(db.get_database_backend(),
        "INSERT INTO network_events (owner_id, vm_id, at, kind, verdict, bytes_in, bytes_out) VALUES (?, ?, 1000, 'http', 'allowed', 10, 20)",
        [owner.into(), vm.into()])).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let rows = network_events::Entity::find().all(&db).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].session_id.is_none());
    assert_eq!((rows[0].bytes_in, rows[0].bytes_out), (10, 20));
}
