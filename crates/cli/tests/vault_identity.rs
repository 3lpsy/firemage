use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

#[test]
fn vault_keys_import_and_rotate_through_the_confined_worker() {
    for program in ["python3", "openssl", "ssh-keygen", "bwrap"] {
        if !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|path| path.join(program).is_file())
        {
            eprintln!("skipping Vault identity acceptance: {program} unavailable");
            return;
        }
    }
    let mut probe = Command::new("bwrap");
    if unsafe { libc::geteuid() } == 0 {
        probe.uid(65534).gid(65534);
    }
    let sandbox = probe
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/",
            "/",
            "--",
            "/bin/true",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !sandbox.is_ok_and(|status| status.success()) {
        eprintln!("skipping Vault identity acceptance: worker namespaces unavailable");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new("python3");
    command
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/vault_identity.py"
        ))
        .arg(env!("CARGO_BIN_EXE_firemage"))
        .arg(root.path());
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
    assert!(String::from_utf8_lossy(&output.stdout).contains("Vault reads: 3"));
}
