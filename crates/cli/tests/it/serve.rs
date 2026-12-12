//! `serve` startup failures that need no database or listener.
use std::process::Command;

/// A log file that cannot be opened stops `serve` before it touches the data directory.
#[test]
fn serve_refuses_a_log_path_it_cannot_open() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let log = directory.path().join("missing/firemage.log");
    let mut command = Command::new(env!("CARGO_BIN_EXE_firemage"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("FIREMAGE_") {
            command.env_remove(name);
        }
    }
    let output = command
        .env("XDG_CONFIG_HOME", directory.path())
        .env_remove("RUST_LOG")
        .args(["serve", "--listen", "127.0.0.1:0", "-d"])
        .arg(&data)
        .arg("--log-path")
        .arg(&log)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("Error: cannot open log_path") && stderr.contains("missing/firemage.log"),
        "{stderr}"
    );
    assert!(!data.exists());
}
