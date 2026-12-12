use super::{classify, completed, completion_code, poll, status_health};
use firemage_mount_types::MountErrorCode;
use firemage_mount_worker::{
    AdmissionDeferred, AdmissionReason, FailureKind, SyncResult, WorkerFailure,
};

#[test]
fn only_typed_admission_contention_retries_other_errors() {
    for reason in [
        AdmissionReason::QueueFull,
        AdmissionReason::PendingSynchronization,
        AdmissionReason::Revoked,
    ] {
        let error = anyhow::Error::from(std::io::Error::other(AdmissionDeferred { reason }))
            .context("admitting current mount binding");
        assert_eq!(classify(&error), MountErrorCode::SyncRetrying);
    }
    for error in [
        std::io::Error::other("mount operation admission deferred: queue full"),
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "source denied"),
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid binding"),
    ] {
        assert_eq!(classify(&error.into()), MountErrorCode::BindingUnavailable);
    }
    assert_eq!(
        classify(&firemage_mount_storage::SourceUnavailable.into()),
        MountErrorCode::SourceUnavailable
    );
}

#[test]
fn poisoned_source_is_retried_before_classifying_its_attachment_failures() {
    use firemage_mount_worker::{AttachmentState, WorkerStatus};
    for (source_connected, source_failed) in [(false, false), (true, false), (true, true)] {
        let mut status = WorkerStatus {
            active_attachment: None,
            activity: None,
            diagnostics: Default::default(),
            revision: 2,
            attachments: 1,
            source_connected,
            source_failed,
            source_epoch: 2,
            failed_attachments: vec![],
            attachment_states: Default::default(),
            attachment_errors: Default::default(),
            error: None,
        };
        for (state, code, reconnect) in [
            (
                AttachmentState::Disconnected,
                MountErrorCode::SyncRetrying,
                true,
            ),
            (
                AttachmentState::Failed,
                MountErrorCode::BindingUnavailable,
                false,
            ),
            (
                AttachmentState::Retrying,
                if source_connected && !source_failed {
                    MountErrorCode::SyncRetrying
                } else {
                    MountErrorCode::SourceUnavailable
                },
                false,
            ),
        ] {
            status.attachment_states.insert("vm".into(), state);
            status
                .attachment_errors
                .insert("vm".into(), "sync failed".into());
            let health = status_health(&status, "vm").unwrap();
            assert_eq!(
                health.code,
                if source_failed {
                    MountErrorCode::SourceUnavailable
                } else {
                    code
                }
            );
            assert_eq!(health.reconnect, !source_failed && reconnect);
        }
    }
}

#[tokio::test]
async fn completed_and_periodic_reconnect_refuse_unacknowledged_recorded_streams() {
    use super::super::state::Outcome;
    use std::{io::Read, os::unix::net::UnixStream};
    for periodic in [false, true] {
        let (_directory, runtime, mut entry) = runtime_entry().await;
        let row = entry.work.row.clone();
        let (stream, mut peer) = UnixStream::pair().unwrap();
        runtime
            .track_cancelled_mount_stream(&row.id, "project", &stream, &Default::default())
            .unwrap();
        runtime
            .mount_streams
            .lock()
            .await
            .insert(row.id.clone(), vec!["project".into()]);
        let (other, mut sibling) = UnixStream::pair().unwrap();
        sibling.set_nonblocking(true).unwrap();
        runtime
            .track_cancelled_mount_stream(&row.id, "other", &other, &Default::default())
            .unwrap();
        runtime
            .mount_streams
            .lock()
            .await
            .get_mut(&row.id)
            .unwrap()
            .push("other".into());
        if periodic {
            entry.outcome = Outcome::Committed;
            poll(&runtime, &mut entry).await;
        } else {
            completed(
                &runtime,
                &mut entry,
                &SyncResult::Failed {
                    failure: WorkerFailure {
                        kind: FailureKind::Retryable,
                        reconnect: true,
                        message: "interrupted transport".into(),
                    },
                },
                Some(super::Health {
                    code: MountErrorCode::SyncRetrying,
                    reconnect: true,
                }),
            )
            .await;
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        assert_eq!(
            entry.outcome,
            Outcome::Failed(MountErrorCode::BindingUnavailable)
        );
        assert!(!entry.is_retryable());
        assert!(runtime.mount_streams.lock().await[&row.id].contains(&"project".into()));
        assert_eq!(
            sibling.read(&mut [0]).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(runtime.mount_leases.lock().unwrap().len(), 2);
    }
}

#[test]
fn deferred_completion_retries_even_with_a_live_attachment() {
    for reason in [
        AdmissionReason::QueueFull,
        AdmissionReason::PendingSynchronization,
        AdmissionReason::Revoked,
    ] {
        assert_eq!(
            completion_code(&SyncResult::Deferred { reason }, None),
            Some(MountErrorCode::SyncRetrying)
        );
    }
    assert_eq!(
        completion_code(
            &SyncResult::Failed {
                failure: WorkerFailure {
                    kind: FailureKind::ActionRequired,
                    reconnect: false,
                    message: "confinement failed".into()
                }
            },
            None
        ),
        Some(MountErrorCode::BindingUnavailable)
    );
    assert_eq!(
        completion_code(
            &SyncResult::Failed {
                failure: WorkerFailure {
                    kind: FailureKind::SourceUnavailable,
                    reconnect: false,
                    message: "source disconnected".into()
                }
            },
            Some(MountErrorCode::SourceUnavailable)
        ),
        Some(MountErrorCode::SourceUnavailable)
    );
    assert_eq!(
        completion_code(&SyncResult::Committed { revision: 2 }, None),
        None
    );
}

#[test]
fn cooperative_yield_keeps_guest_syncing_without_reporting_failure() {
    use firemage_mount_worker::{AttachmentState, WorkerStatus};
    let mut status = WorkerStatus {
        active_attachment: None,
        activity: None,
        diagnostics: Default::default(),
        revision: 2,
        attachments: 1,
        source_connected: true,
        source_failed: false,
        source_epoch: 2,
        failed_attachments: vec![],
        attachment_states: [("vm".into(), AttachmentState::Retrying)].into(),
        attachment_errors: Default::default(),
        error: None,
    };
    assert!(status_health(&status, "vm").is_none());
    assert_eq!(completion_code(&SyncResult::Yielded, None), None);
    status.source_connected = false;
    assert_eq!(
        status_health(&status, "vm").unwrap().code,
        MountErrorCode::SourceUnavailable
    );
}

async fn runtime_entry() -> (
    tempfile::TempDir,
    crate::Runtime,
    super::super::state::Entry,
) {
    use super::super::state::{Entry, Work};
    use crate::{Runtime, guest_control::MountRunIdentity};
    use firemage_guest_control_protocol::Binding;
    use firemage_mount_types::{GuestAttachmentConfig, MountRunPhase};
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec: firemage_wire::VmSpec =
        serde_json::from_value(serde_json::json!({"name":"reconnect"})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let config: GuestAttachmentConfig = serde_json::from_value(serde_json::json!({"attachment":{"mount_id":"project","guest_path":"/workspace"},"limits":{},"ignore":[]})).unwrap();
    let entry = Entry::new(Work {
        row: row.clone(),
        spec,
        run: MountRunIdentity {
            run_token: uuid::Uuid::new_v4().to_string(),
            phase: MountRunPhase::Active,
            control_version: 2,
            boot_bindings: vec![],
            current_bindings: vec![],
            pid: std::process::id() as i32,
            process_start: "current".into(),
        },
        binding: Binding {
            generation: 1,
            config,
        },
        restore: false,
        reset_baseline: false,
        blocking: false,
        deadline: None,
        allow_stopping: false,
        request: "current".into(),
        cancelled: Default::default(),
    });
    (directory, runtime, entry)
}

#[tokio::test]
async fn yielded_completion_reschedules_without_claiming_sync_complete() {
    use super::super::state::Outcome;
    let (_directory, runtime, mut entry) = runtime_entry().await;
    entry.work.restore = true;
    entry.queued = true;
    entry.failures = 2;
    let before = tokio::time::Instant::now();
    completed(&runtime, &mut entry, &SyncResult::Yielded, None).await;
    assert_eq!(entry.outcome, Outcome::Pending);
    assert!(entry.is_retryable());
    assert!(entry.active.is_none());
    assert!(!entry.queued);
    assert!(entry.work.restore);
    assert_eq!(entry.failures, 2);
    assert!(entry.next >= before + std::time::Duration::from_secs(1));
}

#[test]
fn completion_failure_keeps_its_cause_after_worker_health_changes() {
    let result = SyncResult::Failed {
        failure: WorkerFailure {
            kind: FailureKind::Retryable,
            reconnect: true,
            message: "guest read timed out".into(),
        },
    };
    assert_eq!(
        completion_code(&result, None),
        Some(MountErrorCode::SyncRetrying)
    );
    assert_eq!(
        completion_code(&result, Some(MountErrorCode::BindingUnavailable)),
        Some(MountErrorCode::SyncRetrying)
    );
    assert_eq!(
        classify(
            &std::io::Error::other(WorkerFailure {
                kind: FailureKind::RestartRequired,
                reconnect: false,
                message: "upgrade guest".into(),
            })
            .into()
        ),
        MountErrorCode::RestartRequired
    );
}

#[test]
fn old_guest_capability_inside_invalid_reply_requests_restart() {
    let error = crate::guest_control::InvalidControlReply::new(
        firemage_mount_types::mount_upgrade_required().into(),
    );
    assert_eq!(classify(&error.into()), MountErrorCode::RestartRequired);
}
