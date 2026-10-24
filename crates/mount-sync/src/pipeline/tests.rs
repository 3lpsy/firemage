use super::*;
use crate::{
    Coordinator, Side,
    progress::{ActivePlan, Event, Mutation, ProgressStore},
};
use firemage_mount_types::{ConflictPolicy, Digest, Entry, EntryKind, Limits, RelativePath};
use sha2::Digest as _;
use std::collections::BTreeSet;

fn path(index: usize) -> RelativePath {
    RelativePath::new(format!("file-{index:05}").into_bytes()).unwrap()
}
fn entry(index: usize) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 4,
            digest: sha2::Sha256::digest((index as u32).to_le_bytes()).into(),
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}
fn plan(count: usize) -> ActivePlan {
    let source: firemage_mount_types::Manifest = (0..count)
        .map(|index| (path(index), entry(index)))
        .collect();
    ActivePlan {
        version: 3,
        source_topology: Default::default(),
        attachment: "vm".into(),
        source_identity: None,
        guest_identity: Some("guest".into()),
        generation: 0,
        epoch: 0,
        prior_revision: 0,
        revision: 1,
        baseline: None,
        source: source.clone(),
        guest: Default::default(),
        desired_source: source.clone(),
        desired_guest: source,
        decisions: Vec::new(),
        operations: (0..count)
            .map(|index| Mutation {
                side: Side::Guest,
                path: path(index),
                expected: None,
                desired: Some(entry(index)),
                supplier: None,
            })
            .collect(),
    }
}
fn digest(index: usize) -> Digest {
    let EntryKind::File { digest, .. } = entry(index).kind else {
        unreachable!()
    };
    digest
}

#[test]
fn initial_copy_windows_are_bounded_and_do_not_pin_future_duplicates() {
    let mut plan = plan(257);
    for index in [127, 128, 256] {
        plan.operations[index].desired = Some(entry(0));
        plan.source.insert(path(index), entry(0));
    }
    let schedule = Schedule::new(&plan).unwrap().unwrap();
    assert_eq!(schedule.windows, [0..128, 128..256, 256..257]);
    assert_eq!(schedule.staging_bytes, 254 * 4);
    assert!(
        schedule
            .suppliers
            .iter()
            .all(|side| *side == Some(Side::Source))
    );
    let pins = ContentPins {
        external: BTreeSet::from([digest(255)]),
        window: BTreeSet::from([digest(0)]),
    };
    assert!(pins.is_pinned(&digest(0)));
    assert!(pins.is_pinned(&digest(255)));
    assert!(!pins.is_pinned(&digest(128)));
}

#[test]
fn supplier_mutations_hardlink_leaders_and_topology_keep_the_full_barrier() {
    let mut dependency = plan(2);
    dependency.operations[0].side = Side::Source;
    dependency.operations[0].expected = Some(entry(0));
    assert!(Schedule::new(&dependency).unwrap().is_none());
    let mut links = plan(2);
    links.source.get_mut(&path(1)).unwrap().hardlink = Some(path(0));
    assert!(Schedule::new(&links).unwrap().is_none());
    let mut removal = plan(2);
    removal.operations[0].desired = None;
    assert!(Schedule::new(&removal).unwrap().is_none());
}

#[test]
fn nested_directory_creation_and_large_singletons_qualify() {
    let mut plan = plan(3);
    let parent = RelativePath::new(b"dir".to_vec()).unwrap();
    let directory = Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        ..entry(0)
    };
    plan.operations[0].path = parent.clone();
    plan.operations[0].desired = Some(directory.clone());
    plan.source.remove(&path(0));
    plan.source.insert(parent.clone(), directory);
    let nested = RelativePath::new(b"dir/nested".to_vec()).unwrap();
    plan.source.remove(&path(1));
    plan.source.insert(nested.clone(), entry(1));
    plan.operations[1].path = nested;
    let huge = Entry {
        kind: EntryKind::File {
            size: schedule::MAX_BYTES + 1,
            digest: digest(2),
        },
        ..entry(2)
    };
    plan.source.insert(path(2), huge.clone());
    plan.operations[2].desired = Some(huge);
    assert_eq!(Schedule::new(&plan).unwrap().unwrap().windows, [0..2, 2..3]);
}

#[test]
fn version_three_open_gc_keeps_uncertain_data_and_releases_accepted_data() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("objects")).unwrap();
    for index in 0..3 {
        std::fs::write(
            root.path().join("objects").join(hex::encode(digest(index))),
            (index as u32).to_le_bytes(),
        )
        .unwrap();
    }
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(plan(3)).unwrap();
    for index in 0..2 {
        store.append_pending(Event::Intent { index }).unwrap();
    }
    store.flush().unwrap();
    store
        .append(Event::Accepted {
            index: 0,
            entry: Some(entry(0)),
        })
        .unwrap();
    drop(store);
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    assert!(!coordinator.has_content(digest(0)).unwrap());
    assert!(coordinator.has_content(digest(1)).unwrap());
    assert!(!coordinator.has_content(digest(2)).unwrap());
    coordinator.settle_progress().unwrap();
    let owner = &coordinator.progress.owners["vm"];
    assert_eq!(owner.guest[&path(0)], Some(entry(0)));
    assert_eq!(owner.uncertain_batch.len(), 1);
    assert_eq!(owner.pins, BTreeSet::from([digest(1)]));
}

#[test]
fn version_three_dependency_claim_is_rejected_before_progress_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut plan = plan(1);
    plan.guest = plan.source.clone();
    plan.operations[0].expected = Some(entry(0));
    plan.operations[0].side = Side::Source;
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    assert!(store.start(plan).is_err());
    assert!(!root.path().join("progress/active.json").exists());
}
