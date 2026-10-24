use super::*;
#[tokio::test]
async fn stage_files_are_private_and_guest_setup_preserves_numeric_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("seed");
    let input = BootFile {
        path: "nested/file.txt".into(),
        content: "private-data".into(),
        encoding: Default::default(),
        destination: Some("/home/guest/file.txt".into()),
        uid: 1000,
        gid: 1001,
        mode: 0o640,
    };
    stage(&[input], Some("echo ready"), &staging, 1024)
        .await
        .unwrap();
    let mode = std::fs::metadata(staging.join("nested/file.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(
        std::fs::read(staging.join("nested/file.txt")).unwrap(),
        b"private-data"
    );
    assert_eq!(
        std::fs::metadata(staging.join("nested"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
    assert!(setup.contains("--install-files /firemage/input/firemage/file-installs.json"));
    let copies: FileInstallManifest =
        serde_json::from_slice(&std::fs::read(staging.join(FILE_MANIFEST_PATH)).unwrap()).unwrap();
    copies.validate().unwrap();
    assert_eq!(copies.entries.len(), 1);
    let copy = &copies.entries[0];
    assert_eq!(
        (copy.source.as_str(), copy.destination.as_str()),
        ("nested/file.txt", "/home/guest/file.txt")
    );
    assert_eq!((copy.uid, copy.gid, copy.mode), (1000, 1001, 0o640));
    assert!(!setup.contains("private-data"));
}
#[tokio::test]
async fn egress_ca_is_readable_by_name_while_other_seed_files_stay_private() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("seed");
    let file = |path: &str| BootFile {
        path: path.into(),
        content: "data".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o644,
    };
    stage(
        &[file("firemage/ca.pem"), file("firemage/environment.sh")],
        None,
        &staging,
        1024,
    )
    .await
    .unwrap();
    let mode = |path: &str| {
        std::fs::metadata(staging.join(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode(""), 0o711);
    assert_eq!(mode("firemage"), 0o711);
    assert_eq!(mode("firemage/ca.pem"), 0o644);
    assert_eq!(mode("firemage/environment.sh"), 0o600);
    assert_eq!(mode("firemage/setup.sh"), 0o600);
}
#[tokio::test]
async fn removing_inputs_removes_stale_seed_and_plaintext_staging() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("seed");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("old-secret"), "old").unwrap();
    std::fs::write(directory.path().join("seed.ext4"), "disk").unwrap();
    assert!(
        seed(&[], None, directory.path(), 1024)
            .await
            .unwrap()
            .is_none()
    );
    assert!(!staging.exists());
    assert!(!directory.path().join("seed.ext4").exists());
}

#[tokio::test]
async fn staging_enforces_configured_aggregate_including_userdata() {
    let directory = tempfile::tempdir().unwrap();
    let file = BootFile {
        path: "file".into(),
        content: "data".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    assert_eq!(
        stage(
            std::slice::from_ref(&file),
            Some("ok"),
            &directory.path().join("exact"),
            6
        )
        .await
        .unwrap(),
        6
    );
    assert!(
        stage(&[file], Some("ok"), &directory.path().join("over"), 5)
            .await
            .is_err()
    );
    assert!(
        stage(&[], Some("too big"), &directory.path().join("userdata"), 6)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn staging_accepts_files_above_the_former_32_mib_limit() {
    let directory = tempfile::tempdir().unwrap();
    let length = 32 * 1024 * 1024 + 1;
    let file = BootFile {
        path: "file".into(),
        content: "x".repeat(length),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    assert_eq!(
        stage(
            &[file],
            None,
            &directory.path().join("large"),
            length as u64
        )
        .await
        .unwrap(),
        length as u64
    );
}

#[tokio::test]
async fn guest_helper_is_executable_and_started_by_the_existing_setup_hook() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("enabled");
    let helper = BootFile {
        path: "firemage/firemage-guest".into(),
        content: "helper".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o700,
    };
    let terminal = BootFile {
        path: "firemage/terminal.json".into(),
        content: "{}".into(),
        ..helper.clone()
    };
    stage(&[helper, terminal], None, &staging, 1024)
        .await
        .unwrap();
    assert_eq!(
        std::fs::metadata(staging.join("firemage/firemage-guest"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    for parent in [&staging, &staging.join("firemage")] {
        assert_eq!(
            std::fs::metadata(parent).unwrap().permissions().mode() & 0o777,
            0o711
        );
    }
    assert_eq!(
        std::fs::metadata(staging.join("firemage/setup.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
    assert!(setup.contains("mount -t devpts devpts /dev/pts"));
    // The helper finds terminal.json itself; no flag, so older helpers still start.
    assert!(setup.contains("/firemage/input/firemage/firemage-guest </dev/null &"));
    assert!(!setup.contains("--terminal-config"));
    let disabled = directory.path().join("disabled");
    stage(&[], Some("echo ready"), &disabled, 1024)
        .await
        .unwrap();
    assert!(!disabled.join("firemage/firemage-guest").exists());
    assert!(
        !std::fs::read_to_string(disabled.join("firemage/setup.sh"))
            .unwrap()
            .contains("devpts")
    );
}

#[tokio::test]
async fn setup_mounts_volumes_first_and_trusts_the_ca_last() {
    let directory = tempfile::tempdir().unwrap();
    let file = |path: &str, destination: Option<&str>| BootFile {
        path: path.into(),
        content: "data".into(),
        encoding: Default::default(),
        destination: destination.map(Into::into),
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    let staging = directory.path().join("trusted");
    let files = [
        file("firemage/firemage-guest", None),
        file("firemage/control.json", None),
        file("app.conf", Some("/etc/app.conf")),
        file(TRUST_SCRIPT, None),
        file(VOLUMES, None),
    ];
    stage(&files, None, &staging, 1024).await.unwrap();
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
    let position = |needle: &str| setup.find(needle).unwrap();
    let volumes = position("firemage-guest --volumes /firemage/input/firemage/volumes.json\n");
    let install = position("--install-files /firemage/input/firemage/file-installs.json");
    let helper = position("--control /firemage/input/firemage/control.json");
    let trust = position("/bin/sh /firemage/input/firemage/trust-ca.sh || printf");
    assert!(volumes < install && install < helper && helper < trust);
    let staging = directory.path().join("plain");
    stage(&files[..3], None, &staging, 1024).await.unwrap();
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
    assert!(!setup.contains("trust-ca.sh") && !setup.contains("--volumes"));
}

#[tokio::test]
async fn asset_installation_runs_after_volumes_without_starting_a_service() {
    let directory = tempfile::tempdir().unwrap();
    let file = |path: &str| BootFile {
        path: path.into(),
        content: "{}".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    let staging = directory.path().join("seed");
    let mut direct = file("inline.txt");
    direct.destination = Some("/workspace/inline.txt".into());
    stage(&[direct, file(ASSETS), file(VOLUMES)], None, &staging, 1024)
        .await
        .unwrap();
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
    assert!(setup.find("--volumes").unwrap() < setup.find("--install-assets").unwrap());
    assert!(setup.find("--install-assets").unwrap() < setup.find("--install-files").unwrap());
    assert!(setup.contains(
        "/usr/local/bin/firemage-guest --install-assets /firemage/input/firemage/assets.json"
    ));
    assert!(!setup.contains("--control") && !setup.contains("devpts"));
    assert!(setup.contains("if [ ! -x /usr/local/bin/firemage-guest ]"));
}

#[tokio::test]
async fn direct_copy_setup_requires_a_compatible_custom_helper_and_stops_on_failure() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("seed");
    let direct = BootFile {
        path: "input".into(),
        content: "data".into(),
        encoding: Default::default(),
        destination: Some("/workspace/config".into()),
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    stage(&[direct], None, &staging, 1024).await.unwrap();
    let helper = directory.path().join("custom-helper");
    let setup = std::fs::read_to_string(staging.join("firemage/setup.sh"))
        .unwrap()
        .replace(firemage_wire::GUEST_AGENT_PATH, helper.to_str().unwrap())
        .replace("/firemage/input", staging.to_str().unwrap());
    let execute = || {
        std::process::Command::new("sh")
            .args(["-c", &setup])
            .output()
            .unwrap()
    };
    let missing = execute();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("install a compatible firemage-guest")
    );
    for exit in [19, 0] {
        std::fs::write(
            &helper,
            format!("#!/bin/sh\nprintf '%s\\n' \"$*\"\nexit {exit}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let result = execute();
        assert_eq!(result.status.code(), Some(exit));
        let calls = String::from_utf8(result.stdout).unwrap();
        let calls: Vec<_> = calls.lines().collect();
        assert!(calls[0].starts_with("--install-files "));
        assert_eq!(calls.len(), 1);
    }
    stage(&[], None, &directory.path().join("empty"), 0)
        .await
        .unwrap();
}

/// Needs `mkfs.ext4` and `debugfs`: a non-root daemon must not leave its uid on seed inodes.
#[tokio::test]
async fn seed_disk_inodes_are_root_owned_and_private() {
    let directory = tempfile::tempdir().unwrap();
    let secret = BootFile {
        path: "firemage/secrets/token".into(),
        content: "secret".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    let disk = seed(&[secret], Some("echo ready"), directory.path(), 1024)
        .await
        .unwrap()
        .unwrap();
    for (path, mode) in [
        ("/", "0755"),
        ("/firemage", "0700"),
        ("/firemage/secrets", "0700"),
        ("/firemage/secrets/token", "0600"),
        ("/firemage/setup.sh", "0600"),
        ("/user-data", "0600"),
    ] {
        let output = tokio::process::Command::new("debugfs")
            .args(["-R", &format!("stat {path}")])
            .arg(&disk)
            .output()
            .await
            .unwrap();
        let stat = String::from_utf8_lossy(&output.stdout);
        assert!(
            stat.contains("User:     0   Group:     0"),
            "{path}: {stat}"
        );
        assert!(stat.contains(&format!("Mode:  {mode}")), "{path}: {stat}");
    }
}

#[tokio::test]
async fn network_only_helper_runs_setup_without_starting_a_guest_service() {
    let directory = tempfile::tempdir().unwrap();
    let staging = directory.path().join("input");
    let file = |path: &str, content: &str| BootFile {
        path: path.into(),
        content: content.into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    let files = [
        file(
            "firemage/firemage-guest",
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$EVENTS\"\n",
        ),
        file("firemage/network.json", "{}"),
        file(
            "firemage/network.sh",
            "/firemage/input/firemage/firemage-guest --network-setup /firemage/input/firemage/network.json\n",
        ),
    ];
    stage(&files, None, &staging, 4096).await.unwrap();
    let events = directory.path().join("events");
    let bin = directory.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for name in ["mount", "mkdir"] {
        let path = bin.join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 97\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    for name in ["setup.sh", "network.sh"] {
        let path = staging.join("firemage").join(name);
        let script = std::fs::read_to_string(&path)
            .unwrap()
            .replace("/firemage/input", staging.to_str().unwrap());
        let result = tokio::process::Command::new("/bin/sh")
            .args(["-eu", "-c", &script])
            .env("EVENTS", &events)
            .env("PATH", &bin)
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        if name == "setup.sh" {
            assert!(!events.exists(), "network helper started as a daemon");
        }
    }
    assert_eq!(
        std::fs::read_to_string(events).unwrap(),
        format!(
            "--network-setup {}\n",
            staging.join("firemage/network.json").display()
        )
    );
}

#[tokio::test]
async fn custom_disk_uses_preinstalled_helper_and_one_shot_setup_starts_no_service() {
    let directory = tempfile::tempdir().unwrap();
    let file = |path: &str| BootFile {
        path: path.into(),
        content: "{}".into(),
        encoding: Default::default(),
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    };
    for (name, files, resident) in [
        ("custom-control", vec![file("firemage/control.json")], true),
        ("custom-volumes", vec![file(VOLUMES)], false),
        (
            "oci-volumes",
            vec![file(VOLUMES), file("firemage/firemage-guest")],
            false,
        ),
    ] {
        let staging = directory.path().join(name);
        stage(&files, None, &staging, 1024).await.unwrap();
        let setup = std::fs::read_to_string(staging.join("firemage/setup.sh")).unwrap();
        assert_eq!(setup.contains("--control"), resident);
        if name.starts_with("custom") {
            assert!(!staging.join("firemage/firemage-guest").exists());
            assert!(setup.contains("/usr/local/bin/firemage-guest"));
            assert!(setup.contains("install a compatible firemage-guest"));
            assert!(!setup.contains(firemage_wire::SEEDED_GUEST_AGENT_PATH));
        }
        assert!(
            std::process::Command::new("sh")
                .arg("-n")
                .arg(staging.join("firemage/setup.sh"))
                .status()
                .unwrap()
                .success()
        );
    }
}
