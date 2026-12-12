use super::is_worker_reusable;
use firemage_mount_types::MountSource;

#[test]
fn failed_local_sources_and_poisoned_channels_are_recreated() {
    let local = MountSource::Local {
        path: "/workspace".into(),
    };
    let mut status: firemage_mount_worker::WorkerStatus =
        serde_json::from_value(serde_json::json!({
            "attachments": 0, "revision": 0, "error": null,
            "source_connected": true, "source_failed": false, "source_epoch": 0,
            "failed_attachments": [], "attachment_states": {}, "attachment_errors": {}
        }))
        .unwrap();
    assert!(is_worker_reusable(&local, Some(&status)));
    status.source_failed = true;
    assert!(!is_worker_reusable(&local, Some(&status)));
    status.source_failed = false;
    status.source_connected = false;
    assert!(!is_worker_reusable(&local, Some(&status)));
    assert!(!is_worker_reusable(&local, None));
}
