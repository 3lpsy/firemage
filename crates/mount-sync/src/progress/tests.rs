use super::*;
use crate::{Coordinator, Side};
use firemage_mount_types::{ConflictPolicy, Entry, EntryKind, Limits, Manifest, RelativePath};
use std::{io::Write, os::unix::fs::PermissionsExt};
#[path = "tests/compatibility_tests.rs"]
mod compatibility;
#[path = "tests/group_tests.rs"]
mod groups;
#[path = "tests/journal_tests.rs"]
mod journal;
fn path() -> RelativePath {
    RelativePath::new(b"a".to_vec()).unwrap()
}
fn entry() -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 0,
            digest: [0; 32],
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}
fn plan() -> ActivePlan {
    let source = Manifest::from([(path(), entry())]);
    ActivePlan {
        version: 1,
        source_topology: Default::default(),
        attachment: "a".into(),
        source_identity: None,
        guest_identity: Some("guest".into()),
        generation: 1,
        epoch: 7,
        prior_revision: 0,
        revision: 1,
        baseline: None,
        source: source.clone(),
        guest: Default::default(),
        desired_source: source.clone(),
        desired_guest: source,
        decisions: Vec::new(),
        operations: vec![Mutation {
            side: Side::Guest,
            path: path(),
            expected: None,
            desired: Some(entry()),
            supplier: Some(Observation {
                side: Side::Source,
                path: path(),
                entry: Some(entry()),
            }),
        }],
    }
}
#[test]
fn crash_after_accepted_record_settles_owner_and_journal_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(directory.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    store
        .append(Event::Accepted {
            index: 0,
            entry: Some(entry()),
        })
        .unwrap();
    drop(store);
    let mut coordinator = Coordinator::open(
        directory.path(),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    coordinator.settle_progress().unwrap();
    assert_eq!(
        coordinator.progress.owners["a"].guest[&path()],
        Some(entry())
    );
    assert_eq!(
        coordinator.progress.owners["a"].source[&path()],
        Some(entry())
    );
    assert_eq!(coordinator.revision(), 1);
    let marker = coordinator.journal.settled["a"].clone();
    coordinator.settle_progress().unwrap();
    assert_eq!(coordinator.journal.settled["a"], marker);
    assert!(!directory.path().join("progress/active.json").exists());
    assert!(!directory.path().join("progress/active.log").exists());
}

#[test]
fn published_plan_without_log_recovers_without_inventing_effects() {
    let directory = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let store = ProgressStore::open(directory.path(), &limits).unwrap();
    crate::storage::write_json(
        &directory.path().join("progress/active.json"),
        &plan(),
        store.plan_cap(),
    )
    .unwrap();
    drop(store);

    // Reopen twice before settlement, including the formerly missing log on the second open.
    for _ in 0..2 {
        let coordinator =
            Coordinator::open(directory.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
        assert_eq!(coordinator.revision(), 0);
        assert!(
            coordinator
                .progress
                .active
                .as_ref()
                .unwrap()
                .events
                .is_empty()
        );
        assert!(coordinator.progress.owners.is_empty());
    }
    let mut coordinator =
        Coordinator::open(directory.path(), limits, ConflictPolicy::HostWins).unwrap();
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["a"];
    assert!(owner.source.is_empty());
    assert!(owner.guest.is_empty());
    assert!(owner.uncertain_batch.is_empty());
    assert_eq!(coordinator.revision(), 0);
    assert!(!directory.path().join("progress/active.json").exists());
    coordinator.progress.start(plan()).unwrap();
    coordinator
        .progress
        .append(Event::Intent { index: 0 })
        .unwrap();
    coordinator.settle_progress().unwrap();
    assert_eq!(coordinator.progress.owners["a"].uncertain_batch.len(), 1);
}

#[test]
fn reopened_object_plan_settles_only_the_topology_observed_after_key_deletion() {
    let directory = tempfile::tempdir().unwrap();
    let a = path();
    let b = RelativePath::new(b"b").unwrap();
    let c = RelativePath::new(b"c").unwrap();
    let mut follower = entry();
    follower.hardlink = Some(a.clone());
    let mut active = plan();
    active.version = 2;
    active.source_topology = Some(crate::SourceTopology::Objects);
    active.source = [
        (a.clone(), entry()),
        (b.clone(), follower.clone()),
        (c.clone(), follower),
    ]
    .into();
    let mut surviving = entry();
    surviving.hardlink = Some(b.clone());
    active.guest = [(b.clone(), entry()), (c.clone(), surviving)].into();
    active.desired_guest = active.guest.clone();
    active.desired_source = active.guest.clone();
    active.operations = vec![Mutation {
        side: Side::Source,
        path: a.clone(),
        expected: Some(entry()),
        desired: None,
        supplier: Some(Observation {
            side: Side::Guest,
            path: a.clone(),
            entry: None,
        }),
    }];
    let mut store = ProgressStore::open(directory.path(), &Limits::default()).unwrap();
    store.start(active).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    store
        .append(Event::Accepted {
            index: 0,
            entry: None,
        })
        .unwrap();
    drop(store);
    let mut coordinator = Coordinator::open(
        directory.path(),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["a"];
    assert_eq!(owner.source[&a], None);
    assert_eq!(owner.source[&b].as_ref().unwrap().hardlink, None);
    assert_eq!(owner.source[&c].as_ref().unwrap().hardlink, None);
    assert_eq!(owner.guest[&a], None);
    assert!(!owner.guest.contains_key(&b));
    assert!(!owner.guest.contains_key(&c));
}
#[test]
fn torn_final_ack_leaves_uncertain_intent_without_inventing_acceptance() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(directory.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    let log = directory.path().join("progress/active.log");
    let valid = std::fs::metadata(&log).unwrap().len();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(&[1, 2, 3])
        .unwrap();
    drop(store);
    let mut coordinator = Coordinator::open(
        directory.path(),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    assert_eq!(std::fs::metadata(log).unwrap().len(), valid);
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["a"];
    assert_eq!(owner.uncertain_batch.len(), 1);
    assert!(owner.guest.is_empty());
    assert!(owner.source.is_empty());
    assert_eq!(coordinator.revision(), 0);
}
#[test]
fn corrupt_record_and_nonprivate_store_fail_closed() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(directory.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    drop(store);
    let log = directory.path().join("progress/active.log");
    let mut bytes = std::fs::read(&log).unwrap();
    bytes[12] ^= 1;
    std::fs::write(&log, bytes).unwrap();
    assert!(ProgressStore::open(directory.path(), &Limits::default()).is_err());
    std::fs::set_permissions(log, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(ProgressStore::open(directory.path(), &Limits::default()).is_err());
}
#[test]
fn records_cannot_skip_intent_or_acknowledge_another_operation() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(directory.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    assert!(
        store
            .append(Event::Accepted {
                index: 0,
                entry: Some(entry())
            })
            .is_err()
    );
    store.append(Event::Intent { index: 0 }).unwrap();
    assert!(
        store
            .append(Event::Accepted {
                index: 1,
                entry: Some(entry())
            })
            .is_err()
    );
}

#[test]
fn plan_admission_reserves_mutations_and_durable_records_without_double_stream_credit() {
    let directory = tempfile::tempdir().unwrap();
    let mut coordinator = Coordinator::open(
        directory.path(),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    let context = crate::OperationContext::new(&Limits::default(), None).unwrap();
    let initial = context.deadline().unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    coordinator
        .observe_mutation_work(&plan().operations)
        .unwrap();
    let deadline = context.deadline().unwrap();
    assert_eq!(deadline - initial, std::time::Duration::from_millis(1010));
    context
        .scoped("guest")
        .observe_entry("apply", &path(), &entry())
        .unwrap();
    assert_eq!(context.deadline().unwrap(), deadline);
    coordinator
        .observe_mutation_work(&plan().operations)
        .unwrap();
    assert_eq!(context.deadline().unwrap(), deadline);
}
