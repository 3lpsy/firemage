#[tokio::test]
async fn direct_and_remote_resource_transfers_keep_their_routes() {
    let root = tempfile::tempdir().unwrap();
    let database = format!(
        "sqlite://{}?mode=rwc",
        root.path().join("server.db").display()
    );
    let db = firemage_queries::connect(&database).await.unwrap();
    let owner = firemage_queries::add_user(&db, "resource-admin".into(), None, true, None)
        .await
        .unwrap();
    let token = firemage_auth::new_token("api");
    firemage_queries::insert_credential(
        &db,
        &owner.id,
        firemage_auth::token_hash(&token),
        "api",
        "fixture",
        firemage_queries::now() + 3600,
    )
    .await
    .unwrap();
    drop(db);
    let mut command = std::process::Command::new("python3");
    command
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/resource_routes.py"
        ))
        .arg(env!("CARGO_BIN_EXE_firemage"))
        .arg(root.path())
        .arg(database)
        .arg(token);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("FIREMAGE_") {
            command.env_remove(name);
        }
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PASS direct resource transfers"));
    assert!(stdout.contains("PASS remote resource transfers"));
    print!("{stdout}");
}
