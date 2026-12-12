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
async fn granted_hardware_variables_join_the_boot_environment() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(db, Default::default());
    let spec: firemage_wire::VmSpec =
        serde_json::from_value(serde_json::json!({"name":"hardware"})).unwrap();
    let hardware = [
        (
            "USBMUXD_SOCKET_ADDRESS".to_owned(),
            Some("tcp://gateway.firemage.internal:20001".to_owned()),
        ),
        ("DBUS_SYSTEM_BUS_ADDRESS".to_owned(), None),
    ]
    .into();
    let (files, _) = runtime
        .seed_files_with_network(&user.id, &spec, None, &hardware)
        .await
        .unwrap();
    let environment = &files
        .iter()
        .find(|file| file.path == "firemage/environment.sh")
        .unwrap()
        .content;
    assert_eq!(
        environment,
        "export USBMUXD_SOCKET_ADDRESS='tcp://gateway.firemage.internal:20001'\n"
    );
    let manifest = crate::seed::manifest(&spec, false, true);
    assert_eq!(
        manifest.iter().map(|entry| &entry.path).collect::<Vec<_>>(),
        files.iter().map(|file| &file.path).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn managed_control_preserves_opt_in_terminal_and_mounts() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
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
            .seed_files(&user.id, &spec)
            .await
            .unwrap()
            .is_empty()
    );
    spec.web_terminal = Some(Default::default());
    let external = runtime.seed_files(&user.id, &spec).await.unwrap();
    assert!(
        !external
            .iter()
            .any(|file| file.path == "firemage/firemage-guest")
    );
    spec.rootfs = Some(firemage_wire::Asset::Oci {
        connection: Some(firemage_wire::OutboundConnection::direct()),
        image: "example/agent:1".into(),
        size_mib: 2048,
        registry: None,
    });
    assert!(runtime.seed_files(&user.id, &spec).await.is_err());
    tokio::fs::write(dir.path().join("missing-helper"), b"not executable")
        .await
        .unwrap();
    assert!(runtime.seed_files(&user.id, &spec).await.is_err());
    // An explicit guest path is independent of whether the running daemon embeds its fallback.
    let mut helper = [0u8; 120];
    helper[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    helper[16] = 2;
    helper[18] = 62;
    helper[32] = 64;
    helper[54] = 56;
    helper[56] = 1;
    helper[64] = 1;
    tokio::fs::write(dir.path().join("missing-helper"), helper)
        .await
        .unwrap();
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    let entry = |path: &str| files.iter().find(|file| file.path == path).unwrap();
    let helper = entry("firemage/firemage-guest");
    assert_eq!(helper.mode, 0o755);
    assert!(helper.destination.is_none());
    // Session limits reach the helper even when they are the defaults.
    let config: firemage_guest_protocol::TerminalConfig =
        serde_json::from_str(&entry("firemage/terminal.json").content).unwrap();
    assert_eq!(config, Default::default());
    let control: firemage_guest_control_protocol::Config =
        firemage_guest_control_protocol::decode(entry("firemage/control.json").content.as_bytes())
            .unwrap();
    assert!(control.mounts.is_empty());
    assert_eq!(
        control.terminal,
        Some(firemage_guest_protocol::TerminalConfig {
            mount_freezer: true,
            ..Default::default()
        })
    );
    assert!(entry("firemage/control-required").content.is_empty());

    // OCI guests without requested services boot without the helper.
    spec.rootfs = Some(firemage_wire::Asset::Oci {
        connection: Some(firemage_wire::OutboundConnection::direct()),
        image: "example/agent:1".into(),
        size_mib: 2048,
        registry: None,
    });
    spec.web_terminal = None;
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    for disabled in ["firemage/firemage-guest", "firemage/control.json"] {
        assert!(!files.iter().any(|file| file.path == disabled));
    }
    spec.guest_agent = true;
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    assert!(
        files
            .iter()
            .any(|file| file.path == "firemage/firemage-guest")
    );
    let control = files
        .iter()
        .find(|file| file.path == "firemage/control.json")
        .unwrap();
    let control: firemage_guest_control_protocol::Config =
        firemage_guest_control_protocol::decode(control.content.as_bytes()).unwrap();
    assert!(control.terminal.is_none());
    assert!(control.mounts.is_empty());
    for disabled in [
        "firemage/terminal.json",
        "firemage/mounts.json",
        "firemage/control-required",
    ] {
        assert!(
            !files.iter().any(|file| file.path == disabled),
            "{disabled}"
        );
    }

    // A TTY workload tells the helper to serve `main`, and `workload.sh` wraps the command.
    spec.web_terminal = Some(Default::default());
    spec.workload = Some(firemage_wire::Workload {
        tty: true,
        tty_serial: false,
        ..Default::default()
    });
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    let text = |path: &str| {
        let file = files.iter().find(|file| file.path == path).unwrap();
        file.content.clone()
    };
    let config: firemage_guest_protocol::TerminalConfig =
        serde_json::from_str(&text("firemage/terminal.json")).unwrap();
    assert_eq!(
        config.main,
        Some(firemage_guest_protocol::MainConfig { serial: false })
    );
    let control: firemage_guest_control_protocol::Config =
        firemage_guest_control_protocol::decode(text("firemage/control.json").as_bytes()).unwrap();
    assert_eq!(control.terminal.unwrap().main, config.main);
    assert!(text("firemage/workload.sh").contains("--main --"));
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
        "rootfs":{"kind":"oci","image":"example/agent:1","size_mib":2048},
        "network":{"network":"restricted","address":"10.90.0.2","mac":"02:00:00:00:00:02"},
        "environment":{"SECRET":{"secret":"token"}}
    }))
    .unwrap();
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    let manifest = crate::seed::manifest(&spec, true, false);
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
    // Unrestricted networks drop the CA and the managed-OCI trust script.
    assert!(
        files
            .iter()
            .any(|f| f.path == crate::seed_trust::TRUST_SCRIPT)
    );
    assert_eq!(
        crate::seed::manifest(&spec, false, false).len(),
        manifest.len() - 2
    );
}
