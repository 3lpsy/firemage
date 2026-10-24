use super::*;

#[test]
fn command_arguments_survive_shell_metacharacters() {
    let literal = "a 'quote' $HOME `id` ; $(id)\nsecond line";
    let command = vec!["printf".to_owned(), "%s".into(), literal.into()];
    firemage_wire::ensure_command(&command).unwrap();
    let output = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            &(script(VmKind::Job, Some(&command), false) + "\"$@\"\n"),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, literal.as_bytes());
    assert!(
        script(VmKind::Persistent, None, false).contains("firemage_workload_mode='keep-alive'")
    );
    assert!(script(VmKind::Job, None, false).contains("firemage_workload_mode='one-shot'"));
}

#[test]
fn workload_rejects_invalid_command_and_non_oci_guests() {
    for command in [
        serde_json::json!([]),
        serde_json::json!([""]),
        serde_json::json!(["a\0b"]),
    ] {
        let workload: firemage_wire::Workload =
            serde_json::from_value(serde_json::json!({"command":command})).unwrap();
        assert!(workload.validate().is_err());
    }
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"review", "workload":{"command":["/bin/true"]}
    }))
    .unwrap();
    assert!(
        spec.validate()
            .unwrap_err()
            .to_string()
            .contains("managed OCI")
    );
    spec.rootfs = Some(firemage_wire::Asset::Oci {
        connection: Some(firemage_wire::OutboundConnection::direct()),
        image: "example/runner:stable".into(),
        size_mib: 2048,
        registry: None,
    });
    spec.validate().unwrap();
}

#[tokio::test]
async fn legacy_disk_regenerates_for_a_job_but_blocks_persistent_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"review", "kind":"job", "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:stable"}
    }))
    .unwrap();
    let vm = runtime.define(&user.id, spec.clone()).await.unwrap();
    let directory = runtime.directory(&vm.id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("rootfs.ext4"), b"existing guest disk").unwrap();
    // A Job may change its command on an old disk: the base is stamped now and rebuilt later.
    spec.workload = Some(firemage_wire::Workload {
        command: Some(vec!["/bin/true".into()]),
        ..Default::default()
    });
    runtime
        .update(&user.id, &vm.id, spec.clone())
        .await
        .unwrap();
    assert!(directory.join("base-stamp").is_file());
    spec.kind = Some(VmKind::Persistent);
    assert!(
        runtime
            .update(&user.id, &vm.id, spec.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("create a new VM")
    );
    std::fs::write(directory.join("oci-init-version"), b"1\n").unwrap();
    runtime
        .update(&user.id, &vm.id, spec.clone())
        .await
        .unwrap();
    let files = runtime.seed_files(&user.id, &spec).await.unwrap();
    assert!(files.iter().any(|file| file.path == "firemage/workload.sh"
        && file.content.contains("firemage_workload_mode='keep-alive'")
        && file.content.contains("set -- '/bin/true'")));
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"existing guest disk"
    );
}

#[test]
fn web_terminal_uses_existing_managed_setup_without_replacing_disks() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = crate::Runtime::new(
        firemage_queries::DatabaseConnection::Disconnected,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let mut spec: firemage_wire::VmSpec = serde_json::from_value(serde_json::json!({"name":"shell","rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example:test"},"web_terminal":{}})).unwrap();
    assert!(runtime.ensure_web_terminal_init("vm", &spec).is_ok());
    let directory = runtime.directory("vm");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("rootfs.ext4"), b"existing").unwrap();
    assert!(runtime.ensure_web_terminal_init("vm", &spec).is_err());
    spec.web_terminal = None;
    assert!(runtime.ensure_web_terminal_init("vm", &spec).is_ok());
    spec.web_terminal = Some(Default::default());
    for version in [b"1\n", b"2\n", b"3\n", b"4\n", b"5\n", b"6\n"] {
        std::fs::write(directory.join("oci-init-version"), version).unwrap();
        assert!(runtime.ensure_web_terminal_init("vm", &spec).is_ok());
    }
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"existing"
    );
}

#[test]
fn tty_wrap_is_idempotent_and_keeps_the_empty_command_check() {
    // Init sources the script, and with mounts `mount-workload.sh` sources it again.
    let argv = |image: &str, command: Option<&[String]>, sources: usize| {
        let body = format!(
            "set -- {image}\n{}printf '%s|' \"$#\" \"$@\"",
            script(VmKind::Persistent, command, true).repeat(sources)
        );
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &body])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let wrapped = "5|/firemage/input/firemage/firemage-guest|--main|--|/bin/agent|--flag|";
    assert_eq!(argv("/bin/agent --flag", None, 1), wrapped);
    assert_eq!(argv("/bin/agent --flag", None, 2), wrapped);
    let command = vec!["/bin/other".to_owned(), "it's".into()];
    let overridden = "5|/firemage/input/firemage/firemage-guest|--main|--|/bin/other|it's|";
    assert_eq!(argv("/bin/agent", Some(&command), 2), overridden);
    assert_eq!(argv("", None, 2), "0|");
    assert_eq!(argv("''", None, 2), "1||");
    assert!(!script(VmKind::Job, None, false).contains("--main"));
}
