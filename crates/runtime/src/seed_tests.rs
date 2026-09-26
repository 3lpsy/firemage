#[tokio::test]
async fn environment_values_are_literal_shell_data() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let value =
        "apostrophe ' $(touch SHOULD_NOT_EXIST) `touch ALSO_NOT_EXIST` \"quoted\"\nsecond line";
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&user.id, "token", value)
        .await
        .unwrap();
    let spec = serde_json::from_value(serde_json::json!({"name":"env", "environment":{"PLAIN": value, "SECRET":{"secret":"token"}}})).unwrap();
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    let environment = files
        .iter()
        .find(|file| file.path == "firemage/environment.sh")
        .unwrap();
    let script = dir.path().join("env.sh");
    tokio::fs::write(
        &script,
        format!(
            "{}\nprintf '%s\\0%s' \"$PLAIN\" \"$SECRET\"\n",
            environment.content
        ),
    )
    .await
    .unwrap();
    let output = tokio::process::Command::new("/bin/sh")
        .arg(script)
        .current_dir(dir.path())
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, format!("{value}\0{value}").as_bytes());
    assert!(!dir.path().join("SHOULD_NOT_EXIST").exists());
    assert!(!dir.path().join("ALSO_NOT_EXIST").exists());
}

#[tokio::test]
async fn guest_helper_is_only_loaded_when_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            firemage_guest_bin_path: Some(dir.path().join("missing-helper")),
            ..Default::default()
        },
    );
    let mut spec: firemage_wire::VmSpec =
        serde_json::from_value(serde_json::json!({"name":"shell"})).unwrap();
    assert!(
        runtime
            .seed_files("unused", &spec)
            .await
            .unwrap()
            .is_empty()
    );
    spec.web_terminal = Some(Default::default());
    assert!(runtime.seed_files("unused", &spec).await.is_err());
    tokio::fs::write(dir.path().join("missing-helper"), b"not executable")
        .await
        .unwrap();
    assert!(runtime.seed_files("unused", &spec).await.is_err());
    tokio::fs::write(
        dir.path().join("missing-helper"),
        firemage_guest_bundle::bytes(),
    )
    .await
    .unwrap();
    let files = runtime.seed_files("unused", &spec).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "firemage/firemage-guest");
    assert_eq!(files[0].mode, 0o700);
    assert!(files[0].destination.is_none());
}

#[tokio::test]
async fn manifest_matches_seed_files_without_exposing_contents() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    firemage_queries::insert_network(
        &db,
        &user.id,
        "restricted",
        serde_json::json!({"name":"restricted","subnet":"10.90.0.0/24","gateway":"10.90.0.1","policy":{"mode":"firemage-only"}}).to_string(),
    )
    .await
    .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&user.id, "token", "hidden-secret-value")
        .await
        .unwrap();
    let spec: firemage_wire::VmSpec = serde_json::from_value(serde_json::json!({
        "name":"manifest",
        "files":[{"path":"app.conf","destination":"/etc/app.conf","content":"x","mode":420}],
        "web_terminal":{},
        "secret_attachments":[{"secret":"token","destination":"/root/token"}],
        "kind":"job",
        "network":{"network":"restricted","address":"10.90.0.2","mac":"02:00:00:00:00:02"},
        "environment":{"SECRET":{"secret":"token"}}
    }))
    .unwrap();
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    let manifest = crate::seed::manifest(&spec, true);
    let summary = |path: &str, destination: Option<&str>, mode: u32| {
        (path.to_owned(), destination.map(str::to_owned), mode)
    };
    assert_eq!(
        files
            .iter()
            .map(|f| summary(&f.path, f.destination.as_deref(), f.mode))
            .collect::<Vec<_>>(),
        manifest
            .iter()
            .map(|e| summary(&e.path, e.destination.as_deref(), e.mode))
            .collect::<Vec<_>>()
    );
    let json = serde_json::to_string(&manifest).unwrap();
    assert!(json.contains("secret token") && !json.contains("hidden-secret-value"));
    assert_eq!(
        crate::seed::manifest(&spec, false).len(),
        manifest.len() - 1
    );
}
