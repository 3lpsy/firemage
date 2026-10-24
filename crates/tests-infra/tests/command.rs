use std::process::{Command, Stdio};

#[test]
fn full_verification_propagates_direct_suite_failure() {
    use std::os::unix::fs::PermissionsExt;

    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let commands = root.join("commands");
    let binary = root.join("firemage");
    let guest_helper = root.join("candidate-guest");
    std::fs::write(&guest_helper, b"guest candidate").unwrap();
    // Stub interpreters so the real runner exercises every default phase without changing the host.
    for (name, content) in [
        (
            "firemage",
            format!("#!/bin/sh\nprintf 'firemage {}\\n'\n", env!("CARGO_PKG_VERSION")),
        ),
        (
            "sudo",
            "#!/bin/sh\n[ \"$1\" = -n ] || exit 91\nshift\nexec env -u FIREMAGE_GUEST_BIN_PATH \"$@\"\n".into(),
        ),
        (
            "python3",
            "#!/bin/sh\n[ \"$1\" = -u ] || exit 92\n[ \"$FIREMAGE_GUEST_BIN_PATH\" = \"$TEST_GUEST_HELPER\" ] || exit 93\nprintf '%s\\n' \"${2##*/}\" >> \"$TEST_COMMANDS\"\ncase \"$2\" in */test-direct.py) exit 23 ;; esac\n".into(),
        ),
    ] {
        let file = root.join(name);
        std::fs::write(&file, content).unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut paths = vec![root.to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_firemage-tests-infra"))
        .arg("--confirm")
        .arg("--binary")
        .arg(&binary)
        .arg("--fixtures-dir")
        .arg(root)
        .arg("--results-dir")
        .arg(root.join("results"))
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("TEST_COMMANDS", &commands)
        .env("FIREMAGE_GUEST_BIN_PATH", &guest_helper)
        .env("TEST_GUEST_HELPER", &guest_helper)
        .env_remove("FIREMAGE_HARDWARE_KERNEL")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        std::fs::read_to_string(commands)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "test-cli.py",
            "test-mount-remote.py",
            "test-firecracker.py",
            "test-vm.py",
            "test-socks.py",
            "test-direct.py"
        ]
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("direct infrastructure suite failed"),
        "{stderr}"
    );
    assert!(stderr.contains("23"), "{stderr}");
}

#[test]
fn noninteractive_execution_requires_confirmation_before_creating_files() {
    let temporary = tempfile::tempdir().unwrap();
    let results = temporary.path().join("results");
    let output = Command::new(env!("CARGO_BIN_EXE_firemage-tests-infra"))
        .args([
            "--binary",
            "/missing/firemage",
            "--suite",
            "cli",
            "--results-dir",
        ])
        .arg(&results)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("require --confirm"));
    assert!(!results.exists());
}

#[test]
fn invalid_binary_is_rejected_before_creating_results() {
    let temporary = tempfile::tempdir().unwrap();
    let results = temporary.path().join("results");
    let output = Command::new(env!("CARGO_BIN_EXE_firemage-tests-infra"))
        .args(["--confirm", "--binary"])
        .arg(temporary.path())
        .arg("--results-dir")
        .arg(&results)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("regular executable file"));
    assert!(!results.exists());
}

#[test]
fn a_binary_is_required() {
    let output = Command::new(env!("CARGO_BIN_EXE_firemage-tests-infra"))
        .arg("--confirm")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--binary"));
}
