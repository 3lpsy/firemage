use super::*;
use firemage_mount_sync::{
    OperationContext, WorkInterruption, work_interruption, work_interruption_kind,
};

#[test]
fn yielded_sync_keeps_durable_progress_and_retries_without_a_health_error() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(source.path().join(name), vec![name.as_bytes()[0]; 8192]).unwrap();
    }
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    service.definition.limits.max_bytes_per_second = 64 * 1024;
    service.coordinator = firemage_mount_sync::Coordinator::open(
        state.path(),
        service.definition.limits.clone(),
        firemage_mount_types::ConflictPolicy::HostWins,
    )
    .unwrap();
    let context = OperationContext::new(&service.definition.limits, None).unwrap();
    context.request_yield();
    service.coordinator.set_operation_context(Some(context));
    let error = service.sync("vm", false).unwrap_err();
    assert_eq!(
        work_interruption_kind(&error),
        Some(WorkInterruption::Yielded)
    );
    let status = service.status();
    assert_eq!(
        status.attachment_states["vm"],
        crate::AttachmentState::Retrying
    );
    assert!(
        status.attachment_errors.is_empty(),
        "{:?}",
        status.attachment_errors
    );
    assert!(status.error.is_none(), "{:?}", status.error);
    // Yield may follow staging or an accepted write; every installed file is complete.
    for name in ["a", "b"] {
        let path = guest.path().join(name);
        if path.exists() {
            assert_eq!(std::fs::read(path).unwrap(), vec![name.as_bytes()[0]; 8192]);
        }
    }
    let staged: Vec<_> = std::fs::read_dir(state.path().join("objects"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(!staged.is_empty());
    assert!(!guest.path().join("c").exists());
    let revision = status.revision;

    service.coordinator = firemage_mount_sync::Coordinator::open(
        state.path(),
        service.definition.limits.clone(),
        firemage_mount_types::ConflictPolicy::HostWins,
    )
    .unwrap();
    assert!(staged.iter().all(|path| path.is_file()));
    service.tick();
    let status = service.status();
    assert_eq!(status.attachment_states["vm"], crate::AttachmentState::Live);
    assert!(status.error.is_none());
    assert!(status.attachment_errors.is_empty());
    assert!(status.revision > revision);
    for name in ["a", "b", "c"] {
        assert_eq!(
            std::fs::read(guest.path().join(name)).unwrap(),
            vec![name.as_bytes()[0]; 8192]
        );
    }
    drop(service);
    let _ = guest_server.join().unwrap();
}

#[test]
fn successful_sync_and_idle_checks_clear_stale_worker_errors() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("a"), b"a").unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    for _ in 0..2 {
        service.set_error(Some("previous tick failed".into()));
        service.tick();
        assert!(service.status().error.is_none());
        assert_eq!(
            service.status().attachment_states["vm"],
            crate::AttachmentState::Live
        );
    }
    // Real failures and explicit cancellation still retain their diagnostics.
    for error in [
        io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        io::Error::new(io::ErrorKind::TimedOut, "source read stalled"),
        work_interruption(WorkInterruption::Canceled),
    ] {
        service.record_attachment_error("vm", &error);
        if error.kind() == io::ErrorKind::TimedOut {
            assert_eq!(
                service.status().attachment_states["vm"],
                crate::AttachmentState::Retrying
            );
        }
        assert_eq!(service.status().attachment_errors["vm"], error.to_string());
        assert_eq!(
            service.status().error.as_deref(),
            Some(error.to_string().as_str())
        );
    }
    drop(service);
    let _ = guest_server.join().unwrap();
}
