use super::*;
use firemage_wire::LogStream;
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

/// A start error carries the stderr's last non-empty line, sanitized, scrubbed and capped.
#[test]
fn last_line_is_the_final_cause_without_escapes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("firecracker-stderr.log");
    assert_eq!(last_line(&path), None);
    std::fs::write(&path, "").unwrap();
    assert_eq!(last_line(&path), None);
    std::fs::write(&path, "early\n\x1b[31mFailed to exec\x1b[0m\n\n").unwrap();
    assert_eq!(
        last_line(&path).unwrap(),
        "\u{fffd}[31mFailed to exec\u{fffd}[0m"
    );
    std::fs::write(&path, "é".repeat(400)).unwrap();
    assert_eq!(last_line(&path).unwrap(), "é".repeat(256));
    // The line reaches `vms.error`, so credentials are masked.
    std::fs::write(&path, "fetch https://h.test/k?sig=secret-value-123\n").unwrap();
    assert_eq!(last_line(&path).unwrap(), "fetch https://h.test/k?sig=***");
}

/// A writer holding the file open in append mode, as the VMM does, continues at offset 0
/// after a rotation and every byte lands in a segment or the live file.
#[test]
fn rotation_moves_the_live_file_into_ascending_segments_and_keeps_every_byte() {
    use std::io::Write;
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut writer = ProcessLogs::open(dir).unwrap().serial;
    assert_eq!(
        rotate(dir, 16, 8).unwrap(),
        None,
        "missing log is left alone"
    );
    writer.write_all(b"first boot ").unwrap();
    assert_eq!(rotate(dir, 16, 8).unwrap(), None, "under the cap");
    writer.write_all(b"grows past cap").unwrap();
    assert_eq!(rotate(dir, 16, 8).unwrap(), Some(1));
    writer.write_all(b"after rotation").unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log.1")).unwrap(),
        "first boot grows past cap"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log")).unwrap(),
        "after rotation"
    );
    assert_eq!(
        std::fs::metadata(dir.join("serial.log.1"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    writer.write_all(b" and more").unwrap();
    assert_eq!(rotate(dir, 16, 8).unwrap(), Some(2));
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log.2")).unwrap(),
        "after rotation and more"
    );
    assert_eq!(std::fs::read_to_string(dir.join("serial.log")).unwrap(), "");
    assert_eq!(segments(dir, LogStream::Serial), 2);
    // Unrelated suffixes such as restore backups never count as segments.
    std::fs::write(dir.join("firecracker.log.before-restore-x"), "").unwrap();
    assert_eq!(segments(dir, LogStream::Firecracker), 0);
    std::fs::remove_file(dir.join("serial.log")).unwrap();
    std::os::unix::fs::symlink(dir.join("serial.log.1"), dir.join("serial.log")).unwrap();
    assert!(rotate(dir, 16, 8).is_err(), "symlinked live log is refused");
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log.1")).unwrap(),
        "first boot grows past cap"
    );
}

/// Rotation keeps only the newest `keep` segments, so console output cannot fill the disk.
#[test]
fn rotation_deletes_segments_older_than_the_newest_kept() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    for boot in 1..=4u64 {
        std::fs::write(dir.join("serial.log"), format!("boot {boot} output")).unwrap();
        assert_eq!(rotate(dir, 4, 2).unwrap(), Some(boot));
    }
    assert!(!dir.join("serial.log.1").exists() && !dir.join("serial.log.2").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log.3")).unwrap(),
        "boot 3 output"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("serial.log.4")).unwrap(),
        "boot 4 output"
    );
    assert_eq!(
        (
            first_segment(dir, LogStream::Serial),
            segments(dir, LogStream::Serial)
        ),
        (3, 4)
    );
}

async fn runtime_with_vm(
    directory: &std::path::Path,
    serial_max_bytes: Option<u64>,
) -> (crate::Runtime, String, String) {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.into()),
            serial_max_bytes,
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
    std::fs::create_dir_all(runtime.directory(&vm.id)).unwrap();
    (runtime, user.id, vm.id)
}

#[tokio::test]
async fn read_log_resumes_by_offset_resets_on_truncation_and_falls_back_to_legacy() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, user, vm) = runtime_with_vm(directory.path(), None).await;
    let dir = runtime.directory(&vm);
    std::fs::write(dir.join("console.log"), "old combined output").unwrap();
    let page = runtime
        .read_log(&user, &vm, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(page.stream, LogStream::Legacy);
    assert_eq!(page.text, "old combined output");
    std::fs::write(dir.join("serial.log"), "guest\u{1b}[31m").unwrap();
    let page = runtime
        .read_log(&user, &vm, None, None, Some(5), None)
        .await
        .unwrap();
    assert_eq!(
        (page.text.as_str(), page.offset, page.reset),
        ("\u{1b}[31m", 10, false)
    );
    assert!(page.legacy_available);
    std::fs::write(dir.join("serial.log"), "new").unwrap();
    let page = runtime
        .read_log(&user, &vm, None, Some(LogStream::Serial), Some(10), None)
        .await
        .unwrap();
    assert_eq!(
        (page.reset, page.offset, page.base64.as_str()),
        (true, 3, "bmV3")
    );
    assert!(
        runtime
            .read_log("other", &vm, None, None, None, None)
            .await
            .is_err()
    );
    std::fs::remove_file(dir.join("serial.log")).unwrap();
    std::os::unix::fs::symlink(dir.join("console.log"), dir.join("serial.log")).unwrap();
    assert!(
        runtime
            .read_log(&user, &vm, None, Some(LogStream::Serial), None, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn read_log_reports_a_rotation_as_reset_and_serves_segments() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, user, vm) = runtime_with_vm(directory.path(), Some(8)).await;
    let dir = runtime.directory(&vm);
    std::fs::write(dir.join("serial.log"), "one two three").unwrap();
    let live = runtime
        .read_log(&user, &vm, None, None, None, None)
        .await
        .unwrap();
    assert_eq!((live.offset, live.segments), (13, 0));
    let row = firemage_queries::vm(&runtime.db, &user, &vm).await.unwrap();
    assert_eq!(runtime.try_rotate_serial_log(&row).await.unwrap(), Some(1));
    std::fs::write(dir.join("serial.log"), "four").unwrap();
    let page = runtime
        .read_log(&user, &vm, None, None, Some(13), None)
        .await
        .unwrap();
    assert_eq!(
        (page.reset, page.segments, page.first_segment),
        (true, 1, 1)
    );
    let page = runtime
        .read_log(&user, &vm, None, None, Some(0), None)
        .await
        .unwrap();
    assert_eq!(
        (page.text.as_str(), page.offset, page.reset),
        ("four", 4, false)
    );
    let segment = runtime
        .read_log(&user, &vm, None, None, Some(4), Some(1))
        .await
        .unwrap();
    assert_eq!(
        (segment.text.as_str(), segment.offset, segment.segments),
        ("two three", 13, 1)
    );
    let missing = runtime
        .read_log(&user, &vm, None, None, None, Some(2))
        .await
        .unwrap_err();
    assert!(missing.is::<firemage_queries::NotFound>());
    // A defined VM has no VMM writing, so the best-effort path leaves the file alone.
    runtime.rotate_serial_log(&row).await;
    assert_eq!(segments(&dir, LogStream::Serial), 1);
}
