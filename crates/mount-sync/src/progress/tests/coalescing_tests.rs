use super::*;
use crate::progress::{ApplyState, append::Fault};

#[test]
fn adjacent_groups_share_a_barrier_but_each_range_finishes_durably() {
    for separate_ranges in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut coordinator = coordinator(root.path(), group_plan(128));
        let context = OperationContext::new(&Limits::default(), None).unwrap();
        coordinator.set_operation_context(Some(context.clone()));
        let mut destination = guest();
        destination.context = Some(context.clone());
        if separate_ranges {
            let mut state = ApplyState::new(&coordinator.progress.active.as_ref().unwrap().plan);
            for range in [0..64, 64..128] {
                coordinator
                    .apply_progress_range(&mut guest(), &mut destination, &mut state, range)
                    .unwrap();
                let active = coordinator.progress.active.as_ref().unwrap();
                assert_eq!(active.durable, active.events.len());
                assert_eq!(active.durable, destination.accepted * 2);
            }
        } else {
            coordinator
                .apply_progress(&mut guest(), &mut destination)
                .unwrap();
        }
        let active = coordinator.progress.active.as_ref().unwrap();
        assert_eq!(active.barriers, if separate_ranges { 4 } else { 3 });
        assert_eq!(active.durable, 256);
        assert_eq!(destination.accepted, 128);
        assert!(
            destination.durable_at_effect[..64]
                .iter()
                .all(|value| !value)
        );
        assert!(
            destination.durable_at_effect[64..]
                .iter()
                .all(|value| *value)
        );
        assert!(
            context
                .activity()
                .unwrap()
                .metrics
                .first_durable_effect_ns
                .is_some()
        );
    }
}

#[test]
fn torn_next_intent_preserves_prior_outcomes_without_next_group_effects() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(128));
    coordinator.progress.active.as_mut().unwrap().fault = Some(Fault::Append {
        sequence: 129,
        torn: true,
    });
    let mut destination = guest();
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 64);
    assert_eq!(coordinator.progress.active.as_ref().unwrap().durable, 64);
    assert!(coordinator.progress.owners.is_empty());
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened.settle_progress().unwrap();
    let owner = &reopened.progress.owners["a"];
    assert_eq!(owner.guest.len(), 64);
    assert!(owner.uncertain_batch.is_empty());
    assert_eq!(owner.marker.sequence, 128);
}

#[test]
fn failed_shared_barrier_blocks_next_effects_and_memory_only_settlement() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(128));
    coordinator.progress.active.as_mut().unwrap().fault = Some(Fault::Flush { barrier: 2 });
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut destination = guest();
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 64);
    let active = coordinator.progress.active.as_ref().unwrap();
    assert_eq!(active.durable, 64);
    assert_eq!(active.events.len(), 192);
    assert!(
        context
            .activity()
            .unwrap()
            .metrics
            .first_durable_effect_ns
            .is_none()
    );
    assert!(coordinator.settle_progress().is_err());
    assert!(coordinator.progress.owners.is_empty());
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened.settle_progress().unwrap();
    let owner = &reopened.progress.owners["a"];
    assert_eq!(owner.guest.len(), 64);
    assert_eq!(owner.uncertain_batch.len(), 64);
}

#[test]
fn cancellation_at_group_boundary_flushes_prior_acceptance_before_settlement() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(128));
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut destination = guest();
    destination.context = Some(context.clone());
    destination.cancel_after = Some(64);
    let error = coordinator
        .apply_progress(&mut guest(), &mut destination)
        .unwrap_err();
    assert_eq!(
        crate::work_interruption_kind(&error),
        Some(crate::WorkInterruption::Canceled)
    );
    assert_eq!(destination.accepted, 64);
    let active = coordinator.progress.active.as_ref().unwrap();
    assert_eq!(active.barriers, 2);
    assert_eq!(active.durable, 128);
    assert!(
        context
            .activity()
            .unwrap()
            .metrics
            .first_durable_effect_ns
            .is_some()
    );
    coordinator.settle_progress().unwrap();
    assert_eq!(coordinator.progress.owners["a"].guest.len(), 64);
    assert!(coordinator.progress.owners["a"].uncertain_batch.is_empty());
}

#[test]
fn last_group_error_flushes_its_accepted_prefix_before_reopen() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), replacement_plan(66));
    let mut destination = guest();
    destination.fail_after = Some(65);
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 65);
    let active = coordinator.progress.active.as_ref().unwrap();
    assert_eq!(active.barriers, 3);
    assert_eq!(active.durable, 131);
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened.settle_progress().unwrap();
    let owner = &reopened.progress.owners["a"];
    assert_eq!(owner.guest.len(), 65);
    assert_eq!(owner.uncertain_batch.len(), 1);
    assert_eq!(
        owner.uncertain_batch[0].path,
        RelativePath::new(b"file-065".to_vec()).unwrap()
    );
}
