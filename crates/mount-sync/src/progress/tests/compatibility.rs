use super::super::group::{Cursor, Groups};
use super::*;

#[test]
fn version_one_rejects_grouped_intents_and_old_owner_normalizes_without_losing_effects() {
    let root = tempfile::tempdir().unwrap();
    let mut old = super::groups::group_plan(2);
    old.version = 1;
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(old.clone()).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    assert!(store.append(Event::Intent { index: 1 }).is_err());
    drop(store);
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator.settle_progress().unwrap();
    let mut owner = coordinator.progress.owners["a"].clone();
    owner.uncertain = owner.uncertain_batch.pop();
    assert!(owner.uncertain_batch.is_empty());
    coordinator.progress.put_owner(owner).unwrap();
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let owner = reopened.progress.owners["a"].clone();
    assert!(owner.uncertain.is_none());
    assert_eq!(owner.uncertain_batch.len(), 1);
    reopened.progress.put_owner(owner).unwrap();
    for path in std::fs::read_dir(root.path().join("progress")).unwrap() {
        let text = std::fs::read_to_string(path.unwrap().path()).unwrap();
        assert!(!text.contains("\"uncertain\":"));
    }
}

#[test]
fn grouped_log_rejects_duplicate_reordered_oversized_and_unmatched_records() {
    let plan = super::groups::group_plan(65);
    let groups = Groups::new(&plan).unwrap();
    let mut cursor = Cursor::default();
    assert!(
        cursor
            .accept(
                &Event::Accepted {
                    index: 0,
                    entry: None
                },
                64,
                &plan,
                &groups
            )
            .is_err()
    );
    cursor
        .accept(&Event::Intent { index: 0 }, 64, &plan, &groups)
        .unwrap();
    assert!(
        cursor
            .accept(&Event::Intent { index: 0 }, 64, &plan, &groups)
            .is_err()
    );
    assert!(
        cursor
            .accept(&Event::Intent { index: 2 }, 64, &plan, &groups)
            .is_err()
    );
    for index in 1..64 {
        cursor
            .accept(&Event::Intent { index }, 64, &plan, &groups)
            .unwrap();
    }
    assert!(
        cursor
            .accept(&Event::Intent { index: 64 }, 64, &plan, &groups)
            .is_err()
    );
    assert!(
        cursor
            .accept(
                &Event::Accepted {
                    index: 1,
                    entry: None
                },
                64,
                &plan,
                &groups
            )
            .is_err()
    );
    assert!(
        cursor
            .accept(
                &Event::Accepted {
                    index: 0,
                    entry: None
                },
                1024 * 1024,
                &plan,
                &groups
            )
            .is_err()
    );
    cursor
        .accept(
            &Event::Accepted {
                index: 0,
                entry: plan.operations[0].desired.clone(),
            },
            256,
            &plan,
            &groups,
        )
        .unwrap();
    assert!(
        cursor
            .accept(&Event::Intent { index: 64 }, 64, &plan, &groups)
            .is_err()
    );
}

#[test]
fn hardlink_leaders_members_and_topology_operations_are_singletons() {
    let mut plan = super::groups::group_plan(3);
    let leader = plan.operations[0].path.clone();
    let member = plan.operations[1].path.clone();
    plan.source.get_mut(&member).unwrap().hardlink = Some(leader);
    plan.desired_source = plan.source.clone();
    let groups = Groups::new(&plan).unwrap();
    assert_eq!(groups.end(&plan, 0), 1);
    assert_eq!(groups.end(&plan, 1), 2);
    let mut directory = entry();
    directory.kind = EntryKind::Directory;
    plan.operations[0].desired = Some(directory);
    let groups = Groups::new(&plan).unwrap();
    assert_eq!(groups.end(&plan, 0), 1);
    plan.operations[0].desired = None;
    plan.operations[0].expected = Some(entry());
    let groups = Groups::new(&plan).unwrap();
    assert_eq!(groups.end(&plan, 0), 1);
    plan.operations[0].desired = Some(Entry {
        kind: EntryKind::Symlink {
            target: b"target".to_vec(),
        },
        ..entry()
    });
    assert_eq!(Groups::new(&plan).unwrap().end(&plan, 0), 1);
}

#[test]
fn cross_endpoint_equal_ancestor_paths_and_missing_parents_are_not_batched() {
    let mut plan = super::groups::group_plan(3);
    plan.operations[1].side = Side::Source;
    plan.operations[1].path = plan.operations[0].path.clone();
    assert_eq!(Groups::new(&plan).unwrap().end(&plan, 0), 1);
    plan.operations[1].path = RelativePath::new(b"file-000/child".to_vec()).unwrap();
    assert_eq!(Groups::new(&plan).unwrap().end(&plan, 0), 1);
    plan.operations[1].path = RelativePath::new(b"missing-parent/child".to_vec()).unwrap();
    assert_eq!(Groups::new(&plan).unwrap().end(&plan, 0), 1);
}

#[test]
fn parent_directory_changes_affect_only_later_operations_on_the_same_endpoint() {
    let directory = Entry {
        kind: EntryKind::Directory,
        ..entry()
    };
    let parent = RelativePath::new(b"parent".to_vec()).unwrap();
    for side in [Side::Source, Side::Guest] {
        for (before, after) in [
            (None, Some(directory.clone())),
            (Some(entry()), Some(directory.clone())),
            (Some(directory.clone()), None),
            (Some(directory.clone()), Some(entry())),
            (Some(directory.clone()), Some(directory.clone())),
        ] {
            for other_has_parent in [false, true] {
                let mut plan = super::groups::group_plan(0);
                let (target, other, other_side) = match side {
                    Side::Source => (&mut plan.source, &mut plan.guest, Side::Guest),
                    Side::Guest => (&mut plan.guest, &mut plan.source, Side::Source),
                };
                if let Some(before) = &before {
                    target.insert(parent.clone(), before.clone());
                }
                if other_has_parent {
                    other.insert(parent.clone(), directory.clone());
                }
                plan.operations.push(Mutation {
                    side,
                    path: parent.clone(),
                    expected: before.clone(),
                    desired: after.clone(),
                    supplier: None,
                });
                for (side, name) in [
                    (side, "a"),
                    (side, "b"),
                    (other_side, "c"),
                    (other_side, "d"),
                ] {
                    plan.operations.push(Mutation {
                        side,
                        path: RelativePath::new(format!("parent/{name}").into_bytes()).unwrap(),
                        expected: None,
                        desired: Some(entry()),
                        supplier: None,
                    });
                }
                let groups = Groups::new(&plan).unwrap();
                assert_eq!(groups.end(&plan, 0), 1);
                assert_eq!(
                    groups.is_extendable(&plan, 1, 2),
                    after
                        .as_ref()
                        .is_some_and(|entry| matches!(entry.kind, EntryKind::Directory))
                );
                assert_eq!(groups.is_extendable(&plan, 3, 4), other_has_parent);
            }
        }
    }
}

#[test]
fn held_append_descriptor_rejects_nonprivate_permissions_and_shared_inodes() {
    let root = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    let path = root.path().join("progress/active.log");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(store.append(Event::Intent { index: 0 }).is_err());
    assert!(super::super::log::open(&path, store.log_cap()).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::hard_link(&path, root.path().join("alias")).unwrap();
    assert!(super::super::log::open(&path, store.log_cap()).is_err());
}
