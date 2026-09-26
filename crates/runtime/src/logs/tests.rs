use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn process_output_is_separate_and_legacy_history_is_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let old = directory.path().join("console.log");
    std::fs::write(&old, "mixed historical log").unwrap();
    let logs = ProcessLogs::open(directory.path()).unwrap();
    let result = std::process::Command::new("/bin/sh")
        .args(["-c", "printf 'guest output'; printf 'host diagnostic' >&2"])
        .stdout(logs.serial)
        .stderr(logs.stderr)
        .status()
        .unwrap();
    assert!(result.success());
    assert_eq!(
        std::fs::read_to_string(directory.path().join("serial.log")).unwrap(),
        "guest output"
    );
    assert_eq!(
        std::fs::read_to_string(directory.path().join("firecracker-stderr.log")).unwrap(),
        "host diagnostic"
    );
    assert_eq!(
        std::fs::read_to_string(old).unwrap(),
        "mixed historical log"
    );
    assert_eq!(
        std::fs::metadata(directory.path().join("serial.log"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn log_capture_rejects_symlinks_and_non_regular_files() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target");
    std::fs::write(&target, "untouched").unwrap();
    std::os::unix::fs::symlink(&target, directory.path().join("serial.log")).unwrap();
    assert!(ProcessLogs::open(directory.path()).is_err());
    assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
    std::fs::remove_file(directory.path().join("serial.log")).unwrap();
    std::fs::create_dir(directory.path().join("serial.log")).unwrap();
    assert!(ProcessLogs::open(directory.path()).is_err());
}

#[tokio::test]
async fn read_log_resumes_by_offset_resets_on_truncation_and_falls_back_to_legacy() {
    use firemage_wire::LogStream;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(serde_json::json!({"name":"logs"})).unwrap(),
        )
        .await
        .unwrap();
    let dir = runtime.directory(&vm.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("console.log"), "old combined output").unwrap();
    let page = runtime
        .read_log(&user.id, &vm.id, None, None, None)
        .await
        .unwrap();
    assert_eq!(page.stream, LogStream::Legacy);
    assert_eq!(page.text, "old combined output");
    std::fs::write(dir.join("serial.log"), "guest\u{1b}[31m").unwrap();
    let page = runtime
        .read_log(&user.id, &vm.id, None, None, Some(5))
        .await
        .unwrap();
    assert_eq!(
        (page.text.as_str(), page.offset, page.reset),
        ("\u{1b}[31m", 10, false)
    );
    assert!(page.legacy_available);
    std::fs::write(dir.join("serial.log"), "new").unwrap();
    let page = runtime
        .read_log(&user.id, &vm.id, None, Some(LogStream::Serial), Some(10))
        .await
        .unwrap();
    assert_eq!(
        (page.reset, page.offset, page.base64.as_str()),
        (true, 3, "bmV3")
    );
    assert!(
        runtime
            .read_log("other", &vm.id, None, None, None)
            .await
            .is_err()
    );
    std::fs::remove_file(dir.join("serial.log")).unwrap();
    std::os::unix::fs::symlink(dir.join("console.log"), dir.join("serial.log")).unwrap();
    assert!(
        runtime
            .read_log(&user.id, &vm.id, None, Some(LogStream::Serial), None)
            .await
            .is_err()
    );
}
