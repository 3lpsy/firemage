use super::*;

fn status() -> VmMountStatus {
    let token = "11111111-1111-4111-8111-111111111111".to_owned();
    VmMountStatus {
        availability: MountStatusAvailability::Current,
        phase: MountRunPhase::Active,
        run_token: Some(token.clone()),
        mounts: vec![MountAttachmentStatus {
            mount_id: "project".into(),
            guest_path: "/workspace".into(),
            startup: MountStartup::Background,
            boot_startup: Some(MountStartup::Background),
            run_token: Some(token),
            binding_generation: Some(7),
            initial: MountInitialState::Complete,
            health: MountHealth::Disconnected,
            completed_revision: Some(12),
            completed_at_ms: Some(123),
            error: Some(MountProgressError::new(MountErrorCode::SourceUnavailable)),
        }],
    }
}

#[test]
fn public_errors_reject_peer_details_and_complete_requires_fenced_identity() {
    status().ensure_valid().unwrap();
    let mut view = status();
    view.mounts[0].error.as_mut().unwrap().message = "peer diagnostic".into();
    assert!(view.ensure_valid().is_err());
    let mut view = status();
    view.mounts[0].binding_generation = None;
    assert!(view.ensure_valid().is_err());
    let mut view = status();
    view.mounts[0].run_token = Some("22222222-2222-4222-8222-222222222222".into());
    assert!(view.ensure_valid().is_err());
    let mut view = status();
    view.mounts.push(view.mounts[0].clone());
    assert!(view.ensure_valid().is_err());
}

#[test]
fn suspended_and_disconnected_views_preserve_historical_completion_explicitly() {
    let mut view = status();
    assert_eq!(view.mounts[0].health, MountHealth::Disconnected);
    view.phase = MountRunPhase::Suspended;
    view.mounts[0].health = MountHealth::Suspended;
    view.ensure_valid().unwrap();
    let encoded = serde_json::to_vec(&view).unwrap();
    let restored: VmMountStatus = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(restored, view);
    assert_eq!(restored.mounts[0].initial, MountInitialState::Complete);
}
