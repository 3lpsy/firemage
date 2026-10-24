use super::*;
use crate::{Endpoint, OperationContext};
use sha2::Digest as _;
use std::io::{self, Read};

fn file() -> Entry {
    let mut entry = entry();
    entry.kind = EntryKind::File {
        size: 0,
        digest: sha2::Sha256::digest([]).into(),
    };
    entry
}
pub(super) fn group_plan(count: usize) -> ActivePlan {
    let mut plan = plan();
    plan.version = 2;
    plan.source.clear();
    plan.desired_source.clear();
    plan.desired_guest.clear();
    plan.operations.clear();
    for index in 0..count {
        let path = RelativePath::new(format!("file-{index:03}").into_bytes()).unwrap();
        let entry = file();
        plan.source.insert(path.clone(), entry.clone());
        plan.desired_guest.insert(path.clone(), entry.clone());
        plan.operations.push(Mutation {
            side: Side::Guest,
            path,
            expected: None,
            desired: Some(entry),
            supplier: None,
        });
    }
    plan.desired_source = plan.source.clone();
    plan
}
struct Guest {
    manifest: Manifest,
    context: Option<OperationContext>,
    yield_after: Option<usize>,
    cancel_after: Option<usize>,
    fail_after: Option<usize>,
    accepted: usize,
    durable_at_effect: Vec<bool>,
}
impl Endpoint for Guest {
    fn tree_identity(&self) -> Option<&str> {
        Some("guest")
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        Ok(self.manifest.clone())
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        Ok(())
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        _: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.durable_at_effect
            .push(self.context.as_ref().is_some_and(|context| {
                context
                    .activity()
                    .unwrap()
                    .metrics
                    .first_durable_effect_ns
                    .is_some()
            }));
        io::copy(input, &mut io::sink())?;
        if self.fail_after == Some(self.accepted) {
            return Err(io::Error::other("lost ACK after prior accepted effects"));
        }
        self.manifest.insert(path.clone(), desired.clone());
        self.accepted += 1;
        if self.cancel_after == Some(self.accepted) {
            self.context.as_ref().unwrap().cancel();
        }
        if self.yield_after == Some(self.accepted) {
            // Cross the 50 ms work quantum before requesting a yield at this accepted effect.
            std::thread::sleep(std::time::Duration::from_millis(60));
            self.context.as_ref().unwrap().request_yield();
        }
        Ok(desired.clone())
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        panic!("unused removal")
    }
}
fn coordinator(root: &std::path::Path, plan: ActivePlan) -> Coordinator {
    let mut coordinator =
        Coordinator::open(root, Limits::default(), ConflictPolicy::HostWins).unwrap();
    let EntryKind::File { digest, .. } = file().kind else {
        unreachable!()
    };
    std::fs::write(root.join("objects").join(hex::encode(digest)), []).unwrap();
    coordinator.progress.start(plan).unwrap();
    coordinator
}
fn guest() -> Guest {
    Guest {
        manifest: Default::default(),
        context: None,
        yield_after: None,
        cancel_after: None,
        fail_after: None,
        accepted: 0,
        durable_at_effect: Vec::new(),
    }
}

fn replacement_plan(count: usize) -> ActivePlan {
    let mut plan = group_plan(count);
    for operation in &mut plan.operations {
        let mut previous = operation.desired.clone().unwrap();
        previous.mode = 0o600;
        plan.guest.insert(operation.path.clone(), previous.clone());
        operation.expected = Some(previous);
    }
    plan
}

#[test]
fn sixty_four_independent_files_have_exactly_two_durability_barriers() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(64));
    let mut source = guest();
    let mut destination = guest();
    let (_, applied) = coordinator
        .apply_progress(&mut source, &mut destination)
        .unwrap();
    assert_eq!(applied.len(), 64);
    let active = coordinator.progress.active.as_ref().unwrap();
    assert_eq!(active.barriers, 2);
    assert_eq!(active.durable, 128);
    assert!(matches!(active.events[63], Event::Intent { index: 63 }));
    assert!(matches!(
        active.events[64],
        Event::Accepted { index: 0, .. }
    ));
    coordinator.settle_progress().unwrap();
    assert!(coordinator.progress.owners["a"].uncertain_batch.is_empty());
}

#[test]
fn yield_after_one_effect_flushes_its_ack_and_retains_the_other_intents() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), replacement_plan(64));
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut destination = guest();
    destination.context = Some(context);
    destination.yield_after = Some(1);
    let error = coordinator
        .apply_progress(&mut guest(), &mut destination)
        .unwrap_err();
    assert_eq!(
        crate::work_interruption_kind(&error),
        Some(crate::WorkInterruption::Yielded)
    );
    assert_eq!(destination.accepted, 1);
    assert_eq!(coordinator.progress.active.as_ref().unwrap().barriers, 2);
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["a"];
    assert_eq!(owner.guest.len(), 1);
    assert_eq!(owner.uncertain_batch.len(), 63);
}

#[test]
fn a_failed_intent_barrier_has_no_effect_or_owner_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(3));
    coordinator.progress.active.as_mut().unwrap().fault =
        Some(super::super::append::Fault::Flush { barrier: 1 });
    let mut destination = guest();
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 0);
    assert!(coordinator.settle_progress().is_err());
    assert!(coordinator.progress.owners.is_empty());
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened.settle_progress().unwrap();
    assert_eq!(reopened.progress.owners["a"].uncertain_batch.len(), 3);
    assert!(reopened.progress.owners["a"].guest.is_empty());
}

#[test]
fn failed_outcome_flush_cannot_publish_memory_only_acceptance() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), group_plan(3));
    coordinator.progress.active.as_mut().unwrap().fault =
        Some(super::super::append::Fault::Flush { barrier: 2 });
    let mut destination = guest();
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 3);
    assert!(coordinator.settle_progress().is_err());
    assert!(coordinator.progress.owners.is_empty());
    assert!(root.path().join("progress/active.json").exists());
}

#[test]
fn failed_partial_outcome_append_settles_only_the_validated_disk_prefix() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = coordinator(root.path(), replacement_plan(3));
    coordinator.progress.active.as_mut().unwrap().fault =
        Some(super::super::append::Fault::Append {
            sequence: 5,
            torn: true,
        });
    let mut destination = guest();
    assert!(
        coordinator
            .apply_progress(&mut guest(), &mut destination)
            .is_err()
    );
    assert_eq!(destination.accepted, 2);
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["a"];
    assert_eq!(owner.guest.len(), 1);
    assert_eq!(owner.uncertain_batch.len(), 2);
    assert_eq!(owner.marker.sequence, 4);
}

#[test]
fn reopening_each_group_boundary_keeps_exact_partial_facts() {
    for outcomes in 0..=3 {
        let root = tempfile::tempdir().unwrap();
        let mut coordinator = coordinator(root.path(), group_plan(3));
        for index in 0..3 {
            coordinator
                .progress
                .append_pending(Event::Intent { index })
                .unwrap();
        }
        coordinator.progress.flush().unwrap();
        for index in 0..outcomes {
            coordinator
                .progress
                .append_pending(Event::Accepted {
                    index,
                    entry: Some(file()),
                })
                .unwrap();
        }
        coordinator.progress.flush().unwrap();
        drop(coordinator);
        let mut reopened =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        reopened.settle_progress().unwrap();
        let owner = &reopened.progress.owners["a"];
        assert_eq!(owner.guest.len(), outcomes);
        assert_eq!(owner.uncertain_batch.len(), 3 - outcomes);
        let marker = owner.marker.clone();
        reopened.settle_progress().unwrap();
        assert_eq!(reopened.progress.owners["a"].marker, marker);
    }
}

#[test]
fn uncertain_source_and_guest_effects_resolve_only_for_the_observed_tree() {
    let root = tempfile::tempdir().unwrap();
    let mut plan = group_plan(3);
    let first = plan.operations[0].path.clone();
    plan.operations[0].side = Side::Source;
    plan.source.remove(&first);
    plan.guest.insert(first.clone(), file());
    let mut coordinator = coordinator(root.path(), plan.clone());
    for index in 0..3 {
        coordinator
            .progress
            .append_pending(Event::Intent { index })
            .unwrap();
    }
    coordinator.progress.flush().unwrap();
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened.set_binding_generation("a", 1);
    reopened.settle_progress().unwrap();
    reopened
        .resolve_uncertain("another-owner", Some("guest"))
        .unwrap();
    assert_eq!(reopened.progress.owners["a"].uncertain_batch.len(), 2);
    reopened
        .resolve_uncertain("a", plan.guest_identity.as_deref())
        .unwrap();
    assert!(reopened.progress.owners["a"].uncertain_batch.is_empty());
    assert!(reopened.progress.owners["a"].source.is_empty());
    assert!(reopened.progress.owners["a"].guest.is_empty());
}

#[path = "coalescing_tests.rs"]
mod coalescing;
