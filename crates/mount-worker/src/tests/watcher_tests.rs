use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Limits, Permissions};
use std::{
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

const CHILD: &str = "FIREMAGE_MOUNT_WATCH_TEST_CHILD";
const TEST: &str = "tests::watcher_tests::confined_source_watches_become_clean_and_detect_edits";

#[test]
#[ignore = "requires bubblewrap and unprivileged user/PID namespaces"]
fn confined_source_watches_become_clean_and_detect_edits() {
    if std::env::var_os(CHILD).is_some() {
        crate::security::confine().unwrap();
        let mut endpoint = FilesystemEndpoint::open(
            Path::new("/source"),
            Limits::default(),
            Permissions::default(),
        )
        .unwrap();
        endpoint.scan().unwrap();
        assert!(
            !endpoint.is_dirty().unwrap(),
            "completed confined scan stayed dirty"
        );
        std::fs::write("/source/nested/file", b"changed").unwrap();
        assert!(endpoint.is_dirty().unwrap());
        endpoint.scan().unwrap();
        assert!(!endpoint.is_dirty().unwrap());
        return;
    }
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("nested")).unwrap();
    std::fs::write(root.path().join("nested/file"), b"original").unwrap();
    let mut command = crate::launch::sandbox_command();
    command.args([
        "--setenv",
        CHILD,
        "1",
        "--setenv",
        "FIREMAGE_MOUNT_WORKER_ADDRESS_SPACE_MIB",
        "512",
    ]);
    command
        .arg("--ro-bind")
        .arg(std::env::current_exe().unwrap())
        .arg("/test");
    for library in ["/lib", "/lib64", "/usr/lib", "/usr/lib64"] {
        if Path::new(library).exists() {
            command.args(["--ro-bind", library, library]);
        }
    }
    command.arg("--bind").arg(root.path()).arg("/source");
    command.args([
        "--remount-ro",
        "/",
        "--",
        "/test",
        "--exact",
        TEST,
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let output = child.wait_with_output().unwrap();
            panic!(
                "confined watcher probe timed out: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
