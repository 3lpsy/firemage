use crate::{Engine, OutboundMigration};
use firemage_config::Server;

async fn fixture() -> (
    tempfile::TempDir,
    Server,
    std::path::PathBuf,
    String,
    String,
) {
    let directory = tempfile::tempdir().unwrap();
    let config = Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let config_path = directory.path().join("config.toml");
    firemage_config::write_private(
        &config_path,
        format!(
            "[server]\ndata_dir = {:?}\n",
            directory.path().to_str().unwrap()
        )
        .as_bytes(),
    )
    .unwrap();
    let db = firemage_queries::connect(&config.database()).await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let policy = firemage_queries::insert_egress_policy(
        &db,
        &owner,
        &serde_json::from_value(serde_json::json!({
            "alias":"legacy", "policy":{"http":{"rules":[{"host":"example.com", "scheme":"https"}]}}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    db.close().await.unwrap();
    (directory, config, config_path, owner, policy.id)
}

#[tokio::test]
async fn dry_run_keeps_live_config_and_routes_and_apply_is_restartable() {
    let (_directory, config, path, owner, policy_id) = fixture().await;
    let before = std::fs::read(&path).unwrap();
    assert!(Engine::open(config.clone()).await.is_err());
    let migration = OutboundMigration::open(config.clone(), &path, true)
        .await
        .unwrap();
    assert!(
        migration
            .summary()
            .await
            .unwrap()
            .contains("1 stored definitions")
    );
    assert!(migration.apply(&path).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(Engine::open(config.clone()).await.is_err());
    drop(migration);
    let db = firemage_queries::connect(&config.database()).await.unwrap();
    let original = firemage_queries::egress_policy(&db, &owner, &policy_id)
        .await
        .unwrap();
    assert!(
        serde_json::from_str::<serde_json::Value>(&original.spec).unwrap()["http"]["rules"][0]
            .get("connection")
            .is_none()
    );
    db.close().await.unwrap();
    let migration = OutboundMigration::open(config.clone(), &path, false)
        .await
        .unwrap();
    migration.apply(&path).await.unwrap();
    migration.apply(&path).await.unwrap();
    drop(migration);
    let migrated = firemage_config::read(&path, true).unwrap().server;
    assert_eq!(migrated.outbound_configuration_version, Some(1));
    let engine = Engine::open(migrated.clone()).await.unwrap();
    let row = firemage_queries::egress_policy(&engine.runtime.db, &owner, &policy_id)
        .await
        .unwrap();
    let policy: firemage_wire::EgressPolicy = serde_json::from_str(&row.spec).unwrap();
    assert!(
        policy.http.unwrap().rules[0]
            .connection
            .as_ref()
            .unwrap()
            .route
            .is_direct()
    );
    drop(engine);
    let mut edited = migrated;
    edited.session_ttl = Some(3600);
    assert!(Engine::open(edited).await.is_ok());
    assert_eq!(
        std::fs::read(
            config
                .data_dir()
                .join("outbound-migration-backup/config.toml")
        )
        .unwrap(),
        before
    );
}

#[tokio::test]
async fn staged_journal_blocks_startup_and_resumes_with_stable_proxy_ids() {
    let (_directory, config, path, _owner, _policy_id) = fixture().await;
    let migration = OutboundMigration::open(config.clone(), &path, false)
        .await
        .unwrap();
    migration
        .runtime
        .stage_outbound_migration(&path)
        .await
        .unwrap();
    let journal = std::fs::read(config.data_dir().join("outbound-migration-v1.json")).unwrap();
    drop(migration);
    assert!(Engine::open(config.clone()).await.is_err());
    let migration = OutboundMigration::open(config, &path, false).await.unwrap();
    migration.apply(&path).await.unwrap();
    assert_eq!(
        std::fs::read(
            migration
                .runtime
                .config
                .data_dir()
                .join("outbound-migration-v1.json")
        )
        .unwrap(),
        journal
    );
}
