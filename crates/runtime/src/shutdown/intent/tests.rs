use super::*;

fn record(socket: &Path) -> ShutdownRun {
    let metadata = std::fs::metadata(socket).unwrap();
    ShutdownRun {
        pid: Some(123),
        process_start: Some("456".into()),
        socket_device: metadata.dev(),
        socket_inode: metadata.ino(),
        operation: Some(VmShutdownOperation {
            id: uuid::Uuid::new_v4().to_string(),
            requested_at_ms: Some(1234),
            phase: VmShutdownPhase::Unconfirmed,
        }),
    }
}

#[test]
fn legacy_shutdown_records_stay_accepted_and_attempt_updates_are_owned() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let path = directory.path().join("shutdown-request.json");
    let first = record(&socket);
    let mut legacy = serde_json::to_value(&first).unwrap();
    legacy.as_object_mut().unwrap().remove("operation");
    crate::edit::durable_write(&path, &serde_json::to_vec(&legacy).unwrap()).unwrap();
    let decoded = read(&path).unwrap().unwrap();
    assert_eq!(decoded.view().phase, VmShutdownPhase::Accepted);
    assert!(decoded.view().requested_at_ms.is_none());
    crate::edit::durable_write(&path, &serde_json::to_vec(&first).unwrap()).unwrap();
    let second = record(&socket);
    assert!(remove_attempt(&path, &second).is_err());
    assert!(replace_attempt(&path, &second, &first).is_err());
    assert_eq!(read(&path).unwrap().unwrap().view(), first.view());
    let mut accepted = first.clone();
    accepted.operation.as_mut().unwrap().phase = VmShutdownPhase::Accepted;
    replace_attempt(&path, &first, &accepted).unwrap();
    assert!(remove_attempt(&path, &first).is_err());
    remove_attempt(&path, &accepted).unwrap();
    assert!(read(&path).unwrap().is_none());
}

#[test]
fn malformed_or_unbounded_shutdown_records_fail_closed() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shutdown-request.json");
    std::fs::write(&path, vec![b' '; 4097]).unwrap();
    assert!(read(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    assert!(read(&path).is_err());
}
