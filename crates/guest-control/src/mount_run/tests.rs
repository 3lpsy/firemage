use super::{RunControl, storage::Storage};
use crate::mount_progress::ProgressView;
use firemage_guest_control_protocol::{Binding, MountRunBinding};
use firemage_mount_types::*;
use std::{fs::File, sync::Arc};

const KERNEL: &str = "12345678-1234-1234-1234-123456789abc";
const NEXT_KERNEL: &str = "52345678-1234-1234-1234-123456789abc";
const RUN: &str = "22345678-1234-1234-1234-123456789abc";
const OTHER_RUN: &str = "32345678-1234-1234-1234-123456789abc";
const OWNER: &str = "42345678-1234-1234-1234-123456789abc";

fn bindings() -> Vec<Binding> {
    [
        ("background", MountStartup::Background),
        ("blocking", MountStartup::Blocking),
    ]
    .into_iter()
    .map(|(id, startup)| Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: AttachmentDefinition {
                mount_id: id.into(),
                guest_path: format!("/workspace-{id}"),
                direction: Direction::Bidirectional,
                read_only: false,
                permissions: Default::default(),
                startup,
            },
            limits: Default::default(),
            ignore: vec![],
        },
    })
    .collect()
}
fn open(directory: &std::path::Path, progress: Arc<ProgressView>) -> Arc<RunControl> {
    RunControl::open_using(
        Storage::for_test(File::open(directory).unwrap()),
        KERNEL.into(),
        progress,
    )
    .unwrap()
}
fn operation(token: &str, id: u128) -> SyncOperation {
    SyncOperation {
        run_token: token.into(),
        binding_generation: 1,
        operation_id: uuid::Uuid::from_u128(id).to_string(),
    }
}
fn complete(
    run: &RunControl,
    token: &str,
    id: &str,
    operation_id: u128,
    epoch: u64,
    revision: u64,
) -> SyncTicket {
    let ticket = run
        .begin(id, epoch, operation(token, operation_id), None)
        .unwrap();
    run.committed(id, epoch, &ticket, revision).unwrap();
    ticket
}

#[test]
fn boot_release_waits_for_blocking_and_replay_never_thaws_a_later_suspension() {
    let directory = tempfile::tempdir().unwrap();
    let view = ProgressView::new().unwrap();
    let run = open(directory.path(), view.clone());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    assert!(run.release(RUN, &boot).is_err());
    complete(&run, RUN, "blocking", 1, 1, 1);
    run.release(RUN, &boot).unwrap();
    assert_eq!(view.status().unwrap().phase, MountRunPhase::Active);
    assert_eq!(
        view.status().unwrap().mounts[0].initial,
        MountInitialState::Pending
    );
    let ready = std::fs::read(directory.path().join("ready")).unwrap();
    let marker: serde_json::Value = serde_json::from_slice(&ready).unwrap();
    assert_eq!(marker["run_token"], RUN);
    run.suspend(RUN, OWNER).unwrap();
    run.release(RUN, &boot).unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("ready")).unwrap(),
        ready
    );
    assert_eq!(view.status().unwrap().phase, MountRunPhase::Suspended);
    assert!(run.is_resume_required(RUN, OWNER).is_err());
    let reloaded = open(directory.path(), ProgressView::new().unwrap());
    reloaded.adopt(RUN, &boot, &definitions).unwrap();
    reloaded.release(RUN, &boot).unwrap();
    assert_eq!(
        reloaded.progress.status().unwrap().phase,
        MountRunPhase::Suspended
    );
}

#[test]
fn suspension_invalidates_old_operations_and_requires_all_mounts_for_owned_resume() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    let old = complete(&run, RUN, "blocking", 1, 1, 1);
    run.release(RUN, &boot).unwrap();
    run.suspend(RUN, OWNER).unwrap();
    let obsolete = run.committed("blocking", 1, &old, 2).unwrap_err();
    assert!(firemage_mount_sync::is_changed(&obsolete));
    assert!(run.suspend(RUN, OTHER_RUN).is_err());
    assert!(run.is_resume_required(RUN, OTHER_RUN).is_err());
    complete(&run, RUN, "blocking", 2, 1, 2);
    assert!(run.is_resume_required(RUN, OWNER).is_err());
    complete(&run, RUN, "background", 3, 1, 2);
    assert!(run.is_resume_required(RUN, OWNER).unwrap());
    run.resume(RUN, OWNER).unwrap();
    assert!(!run.is_resume_required(RUN, OWNER).unwrap());
    run.suspend(RUN, OTHER_RUN).unwrap();
    assert!(run.is_resume_required(RUN, OWNER).is_err());
}

#[test]
fn run_adoption_is_exact_idempotent_and_a_new_suspended_run_loses_old_completion() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    complete(&run, RUN, "blocking", 1, 1, 1);
    run.adopt(RUN, &boot, &definitions).unwrap();
    assert_eq!(
        run.progress.status().unwrap().mounts[1].initial,
        MountInitialState::Complete
    );
    let mut changed = boot.clone();
    changed[0].startup = MountStartup::Blocking;
    assert!(run.adopt(RUN, &changed, &definitions).is_err());
    assert!(run.adopt(OTHER_RUN, &boot, &definitions).is_err());
    run.suspend(RUN, OWNER).unwrap();
    run.adopt(OTHER_RUN, &boot, &definitions).unwrap();
    let status = run.progress.status().unwrap();
    assert_eq!(status.phase, MountRunPhase::Suspended);
    assert!(
        status
            .mounts
            .iter()
            .all(|mount| mount.initial == MountInitialState::Pending)
    );
    assert!(run.release(OTHER_RUN, &boot).is_err());
    assert!(run.begin("blocking", 1, operation(RUN, 4), None).is_err());
}

#[test]
fn completion_requires_current_operation_epoch_generation_and_durable_storage() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    let first = run.begin("blocking", 1, operation(RUN, 1), None).unwrap();
    let second = run.begin("blocking", 2, operation(RUN, 2), None).unwrap();
    assert!(run.committed("blocking", 1, &first, 1).is_err());
    assert!(run.committed("blocking", 1, &second, 1).is_err());
    assert!(
        run.begin(
            "blocking",
            2,
            SyncOperation {
                binding_generation: 2,
                ..operation(RUN, 3)
            },
            None
        )
        .is_err()
    );
    std::fs::remove_file(directory.path().join("run.json")).unwrap();
    std::fs::create_dir(directory.path().join("run.json")).unwrap();
    assert!(run.committed("blocking", 2, &second, 1).is_err());
    assert_eq!(
        run.progress.status().unwrap().availability,
        MountStatusAvailability::Unavailable
    );
    assert!(run.release(RUN, &boot).is_err());
}

#[test]
fn final_flush_covers_unconnected_outbound_bindings_and_changes_only_after_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let mut definitions = bindings();
    definitions[0].config.attachment.direction = Direction::HostToVm;
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    let request = run.request_flush().unwrap();
    assert_eq!(request.bindings, [("blocking".into(), 1)].into());
    run.advance_flush(|required| {
        assert_eq!(required, &request);
        false
    })
    .unwrap();
    assert_eq!(run.read_flush(true).unwrap(), None);
    // A never-connected or failed outbound root remains required until an authorized removal.
    run.replace_bindings(&[
        (definitions[0].clone(), true),
        (definitions[1].clone(), false),
    ])
    .unwrap();
    run.advance_flush(|required| {
        assert_eq!(required.bindings, request.bindings);
        false
    })
    .unwrap();
    assert_eq!(run.read_flush(true).unwrap(), None);
    run.replace_bindings(&[(definitions[0].clone(), true)])
        .unwrap();
    run.advance_flush(|required| required.bindings.is_empty())
        .unwrap();
    let completed = run.read_flush(true).unwrap().unwrap();
    assert_eq!(completed.token, request.token);
    assert!(completed.bindings.is_empty());
    assert_eq!(run.read_flush(false).unwrap(), Some(completed));
}

#[test]
fn final_flush_survives_reopening_in_its_boot_and_is_discarded_in_the_next() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    let request = run.request_flush().unwrap();
    run.advance_flush(|_| true).unwrap();
    // The workload helper is another process that opens the same boot's state.
    let helper = open(directory.path(), ProgressView::new().unwrap());
    assert_eq!(helper.read_flush(false).unwrap(), Some(request.clone()));
    assert_eq!(helper.read_flush(true).unwrap(), Some(request));
    let next = RunControl::open_using(
        Storage::for_test(File::open(directory.path()).unwrap()),
        NEXT_KERNEL.into(),
        ProgressView::new().unwrap(),
    )
    .unwrap();
    assert_eq!(next.read_flush(false).unwrap(), None);
    assert_eq!(next.read_flush(true).unwrap(), None);
    // The earlier boot's record cannot authorize a request either.
    assert!(next.request_flush().is_err());
    assert_eq!(next.read_flush(false).unwrap(), None);
}

#[test]
fn repaired_bindings_and_live_added_mounts_can_replay_adoption_without_old_health() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    complete(&run, RUN, "blocking", 1, 1, 1);
    run.replace_bindings(&[
        (definitions[0].clone(), true),
        (definitions[1].clone(), false),
    ])
    .unwrap();
    assert_eq!(
        run.progress.status().unwrap().mounts[1].health,
        MountHealth::Failed
    );
    let mut third = definitions[0].clone();
    third.config.attachment.mount_id = "live".into();
    third.config.attachment.guest_path = "/workspace-live".into();
    let current = vec![definitions[0].clone(), definitions[1].clone(), third];
    run.replace_bindings(
        &current
            .iter()
            .cloned()
            .map(|binding| (binding, true))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    run.adopt(RUN, &boot, &current).unwrap();
    let progress = run.progress.status().unwrap();
    assert_eq!(progress.mounts[1].health, MountHealth::Disconnected);
    assert_eq!(progress.mounts[1].initial, MountInitialState::Complete);
    assert_eq!(progress.mounts[1].error, None);
    assert_eq!(progress.mounts[2].boot_startup, None);
}

#[test]
fn suspension_abort_requires_exact_owner_and_current_set_without_creating_completion() {
    let directory = tempfile::tempdir().unwrap();
    let run = open(directory.path(), ProgressView::new().unwrap());
    let definitions = bindings();
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    run.suspend(RUN, OWNER).unwrap();
    assert!(
        run.is_abort_required(RUN, OWNER, &boot).is_err(),
        "initial barrier cannot be aborted"
    );
    complete(&run, RUN, "blocking", 1, 1, 1);
    complete(&run, RUN, "background", 2, 1, 1);
    run.resume(RUN, OWNER).unwrap();
    run.suspend(RUN, OTHER_RUN).unwrap();
    assert!(run.is_abort_required(RUN, OWNER, &boot).is_err());
    let mut stale = boot.clone();
    stale[0].generation += 1;
    assert!(run.is_abort_required(RUN, OTHER_RUN, &stale).is_err());
    assert!(run.is_abort_required(RUN, OTHER_RUN, &boot).unwrap());
    let ready = std::fs::read(directory.path().join("ready")).unwrap();
    run.abort(RUN, OTHER_RUN).unwrap();
    assert!(!run.is_abort_required(RUN, OTHER_RUN, &boot).unwrap());
    let progress = run.progress.status().unwrap();
    assert_eq!(progress.phase, MountRunPhase::Active);
    assert!(
        progress
            .mounts
            .iter()
            .all(|row| row.initial == MountInitialState::Complete
                && row.health == MountHealth::Disconnected
                && row.completed_revision == Some(1))
    );
    assert_eq!(
        std::fs::read(directory.path().join("ready")).unwrap(),
        ready
    );
    assert_eq!(run.read_flush(true).unwrap(), None);
}

#[test]
fn renewal_fences_only_selected_binding_and_preserves_other_failures() {
    use firemage_mount_sync::Endpoint;
    let state = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let registry = crate::mounts::Registry::new().unwrap();
    let mut definitions = bindings();
    for binding in &mut definitions {
        let path = root.path().join(&binding.config.attachment.mount_id);
        std::fs::create_dir(&path).unwrap();
        binding.config.attachment.guest_path = path.to_str().unwrap().into();
    }
    registry.replace(definitions.clone()).unwrap();
    let run = open(state.path(), registry.progress.clone());
    assert!(registry.run.set(run.clone()).is_ok());
    let boot = definitions
        .iter()
        .map(MountRunBinding::from)
        .collect::<Vec<_>>();
    run.adopt(RUN, &boot, &definitions).unwrap();
    for id in ["background", "blocking"] {
        run.failure(RUN, id, 1, MountErrorCode::BindingUnavailable)
            .unwrap();
    }
    let mut retired = registry.fenced_endpoint_for_test("background").unwrap();
    let mut sibling = registry.fenced_endpoint_for_test("blocking").unwrap();
    registry.renew(RUN, "background", 1, 2).unwrap();
    assert!(retired.scan().is_err());
    assert!(sibling.scan().is_ok());
    let progress = registry.progress.status().unwrap();
    let renewed = progress
        .mounts
        .iter()
        .find(|mount| mount.mount_id == "background")
        .unwrap();
    assert_eq!(renewed.binding_generation, Some(2));
    assert_eq!(renewed.health, MountHealth::Pending);
    let unchanged = progress
        .mounts
        .iter()
        .find(|mount| mount.mount_id == "blocking")
        .unwrap();
    assert_eq!(unchanged.health, MountHealth::Failed);
    assert_eq!(unchanged.binding_generation, Some(1));
    assert!(registry.renew(OTHER_RUN, "background", 2, 3).is_err());
    assert!(registry.renew(RUN, "background", 7, 8).is_err());
}
