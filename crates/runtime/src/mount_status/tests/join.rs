use super::super::{
    authority::Authority,
    join::{joined, suspended, unavailable},
};
use crate::guest_control::MountRunIdentity;
use firemage_guest_control_protocol::{Binding, MOUNT_CONTROL_VERSION, MountRunBinding};
use firemage_mount_types::*;

fn fixture() -> (
    AttachmentDefinition,
    Authority,
    MountRunIdentity,
    VmMountStatus,
) {
    let attachment: AttachmentDefinition = serde_json::from_value(serde_json::json!({
        "mount_id": uuid::Uuid::new_v4(), "guest_path": "/workspace"
    }))
    .unwrap();
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name": "workspace", "source": {"kind": "remote", "endpoint_id": "offline"}
    }))
    .unwrap();
    let authority = Authority {
        row: Some(firemage_orm::mounts::Model {
            id: attachment.mount_id.clone(),
            owner_id: uuid::Uuid::new_v4().to_string(),
            name: definition.name.clone(),
            revision: 1,
            source_identity: "remote:offline".into(),
            spec: serde_json::to_string(&definition).unwrap(),
        }),
        error: None,
    };
    let binding = Binding {
        generation: 7,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: attachment.clone(),
            limits: definition.limits,
            ignore: definition.ignore,
        },
    };
    let run = MountRunIdentity {
        run_token: uuid::Uuid::new_v4().to_string(),
        phase: MountRunPhase::Active,
        control_version: MOUNT_CONTROL_VERSION,
        boot_bindings: vec![MountRunBinding::from(&binding)],
        current_bindings: vec![binding],
        pid: 1234,
        process_start: "process-identity".into(),
    };
    let guest = VmMountStatus {
        availability: MountStatusAvailability::Current,
        phase: run.phase,
        run_token: Some(run.run_token.clone()),
        mounts: vec![MountAttachmentStatus {
            mount_id: attachment.mount_id.clone(),
            guest_path: attachment.guest_path.clone(),
            startup: MountStartup::Background,
            boot_startup: Some(MountStartup::Background),
            run_token: Some(run.run_token.clone()),
            binding_generation: Some(7),
            initial: MountInitialState::Complete,
            health: MountHealth::Healthy,
            completed_revision: Some(10),
            completed_at_ms: Some(20),
            error: None,
        }],
    };
    (attachment, authority, run, guest)
}

#[test]
fn completion_requires_current_run_generation_and_catalog_definition() {
    let (attachment, authority, run, mut guest) = fixture();
    let join = |guest: &VmMountStatus| {
        joined(
            std::slice::from_ref(&attachment),
            std::slice::from_ref(&authority),
            &run,
            guest,
        )
    };
    assert_eq!(join(&guest).mounts[0].initial, MountInitialState::Complete);
    guest.mounts[0].binding_generation = Some(6);
    assert_eq!(join(&guest).mounts[0].initial, MountInitialState::Pending);
    guest.mounts[0].binding_generation = Some(7);
    guest.run_token = Some(uuid::Uuid::new_v4().to_string());
    assert_eq!(join(&guest).availability, MountStatusAvailability::Stale);
    guest.run_token = Some(run.run_token.clone());
    let mut changed = authority.clone();
    let row = changed.row.as_mut().unwrap();
    let mut definition: MountDefinition = serde_json::from_str(&row.spec).unwrap();
    definition.ignore.push("newly-hidden".into());
    row.spec = serde_json::to_string(&definition).unwrap();
    let status = joined(&[attachment], &[changed], &run, &guest);
    assert_eq!(status.mounts[0].initial, MountInitialState::Pending);
    assert_eq!(
        status.mounts[0].error.as_ref().unwrap().code,
        MountErrorCode::BindingUnavailable
    );
}

#[test]
fn next_boot_preference_is_separate_from_captured_boot_and_later_health() {
    let (mut attachment, authority, mut run, mut guest) = fixture();
    attachment.startup = MountStartup::Blocking;
    guest.mounts[0].health = MountHealth::Retrying;
    guest.mounts[0].error = Some(MountProgressError::new(MountErrorCode::SyncRetrying));
    let status = joined(
        std::slice::from_ref(&attachment),
        std::slice::from_ref(&authority),
        &run,
        &guest,
    );
    status.ensure_valid().unwrap();
    assert_eq!(status.mounts[0].startup, MountStartup::Blocking);
    assert_eq!(
        status.mounts[0].boot_startup,
        Some(MountStartup::Background)
    );
    assert_eq!(status.mounts[0].initial, MountInitialState::Complete);
    assert_eq!(status.mounts[0].health, MountHealth::Retrying);
    run.boot_bindings.clear();
    assert_eq!(
        joined(&[attachment], &[authority], &run, &guest).mounts[0].boot_startup,
        None
    );
}

#[test]
fn revoked_or_unavailable_progress_cannot_reuse_a_previous_completion() {
    let (attachment, mut authority, run, guest) = fixture();
    authority.error = Some(MountErrorCode::Removed);
    let status = joined(
        std::slice::from_ref(&attachment),
        &[authority],
        &run,
        &guest,
    );
    status.ensure_valid().unwrap();
    assert_eq!(status.mounts[0].initial, MountInitialState::Pending);
    assert_eq!(status.mounts[0].completed_revision, None);
    assert_eq!(
        status.mounts[0].error.as_ref().unwrap().message,
        MountErrorCode::Removed.message()
    );
    let fallback = unavailable(&[attachment], MountStatusAvailability::Stopped, None);
    assert_eq!(fallback.run_token, None);
    assert_eq!(fallback.mounts[0].initial, MountInitialState::Pending);
    assert_eq!(fallback.mounts[0].binding_generation, None);
}

#[test]
fn saved_owned_suspension_exposes_the_binding_without_inventing_completion() {
    let (attachment, authority, mut run, _) = fixture();
    run.phase = MountRunPhase::Suspended;
    let status = joined(
        std::slice::from_ref(&attachment),
        &[authority],
        &run,
        &suspended(std::slice::from_ref(&attachment), &run),
    );
    status.ensure_valid().unwrap();
    assert_eq!(status.availability, MountStatusAvailability::Current);
    assert_eq!(status.phase, MountRunPhase::Suspended);
    assert_eq!(status.mounts[0].binding_generation, Some(7));
    assert_eq!(status.mounts[0].initial, MountInitialState::Pending);
    assert_eq!(status.mounts[0].health, MountHealth::Suspended);
    assert_eq!(status.mounts[0].completed_revision, None);
}

#[test]
fn legacy_oversized_identity_sets_have_a_bounded_unavailable_projection() {
    let attachments: Vec<_> = (0..32)
        .map(|index| AttachmentDefinition {
            mount_id: format!("00000000-0000-4000-8000-{index:012x}"),
            guest_path: format!("/workspace-{index}/{}", "x".repeat(2048)),
            startup: Default::default(),
            direction: Default::default(),
            read_only: false,
            permissions: Default::default(),
        })
        .collect();
    let status = crate::mount_status::view::bounded(unavailable(
        &attachments,
        MountStatusAvailability::Stopped,
        None,
    ))
    .unwrap();
    assert_eq!(status.availability, MountStatusAvailability::Stopped);
    assert!(status.mounts.is_empty());
    assert!(serde_json::to_vec(&status).unwrap().len() < MAX_PUBLIC_MOUNT_STATUS_BYTES);
}
