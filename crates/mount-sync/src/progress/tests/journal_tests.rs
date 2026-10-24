use super::super::group::{Groups, MAX_BYTES};
use super::*;
use sha2::{Digest, Sha256};

#[test]
fn admission_reuses_sizes_without_changing_frame_log_or_group_allowances() {
    let mut plan = super::groups::group_plan(64);
    for operation in &mut plan.operations {
        operation
            .desired
            .as_mut()
            .unwrap()
            .xattrs
            .insert("user.padding".into(), vec![255; 6000]);
    }
    let (admitted, reserved) = assert_admission_bounds(&plan);
    let mut total = 0;
    let expected_end = reserved
        .iter()
        .take_while(|bytes| {
            total += **bytes;
            total <= MAX_BYTES
        })
        .count();
    assert!(expected_end > 1 && expected_end < 64);
    assert_eq!(admitted.end(&plan, 0), expected_end);
    assert_eq!(Groups::new(&plan).unwrap().end(&plan, 0), expected_end);

    let mut shapes = super::groups::group_plan(101);
    let mut file = entry();
    file.kind = EntryKind::File {
        size: 1000,
        digest: std::array::from_fn(|index| (index * 8) as u8),
    };
    file.xattrs
        .insert("user.\"\\\n\té".into(), vec![0, 9, 10, 99, 100, 255]);
    file.modified_ns = Some(i64::MIN);
    shapes.operations[0].desired = Some(file.clone());
    file.hardlink = Some(shapes.operations[0].path.clone());
    shapes.operations[1].desired = Some(file);
    shapes.operations[2].desired = Some(Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        ..entry()
    });
    shapes.operations[3].desired = Some(Entry {
        kind: EntryKind::Symlink {
            target: vec![b'f', b'\\', b'"', b'\t', 255],
        },
        ..entry()
    });
    shapes.operations[4].expected = Some(entry());
    shapes.operations[4].desired = None;
    shapes.operations[100].expected = shapes.operations[100].desired.clone();
    shapes.operations[100].desired.as_mut().unwrap().mode = 0o755;
    shapes.source = shapes
        .operations
        .iter()
        .filter_map(|operation| {
            operation
                .desired
                .clone()
                .map(|entry| (operation.path.clone(), entry))
        })
        .collect();
    shapes.guest = shapes
        .operations
        .iter()
        .filter_map(|operation| {
            operation
                .expected
                .clone()
                .map(|entry| (operation.path.clone(), entry))
        })
        .collect();
    shapes.desired_source = shapes.source.clone();
    shapes.desired_guest = shapes.source.clone();
    let (admitted, _) = assert_admission_bounds(&shapes);
    assert_eq!(admitted.end(&shapes, 0), 1);
}

fn assert_admission_bounds(plan: &ActivePlan) -> (Groups, Vec<usize>) {
    let mut frame = 0;
    let mut cap = 0;
    let mut reserved = Vec::new();
    for (index, operation) in plan.operations.iter().enumerate() {
        let intent = serde_json::to_vec(&Event::Intent { index }).unwrap().len();
        let accepted = serde_json::to_vec(&Event::Accepted {
            index,
            entry: operation.desired.clone(),
        })
        .unwrap()
        .len();
        frame = frame.max(intent + 256).max(accepted + 256);
        cap += (intent + accepted + 2 * (256 + 44)) as u64;
        reserved.push(intent + accepted + 88 + 256);
    }
    let admitted = Groups::new_admitted(plan, frame, cap).unwrap();
    assert!(Groups::new_admitted(plan, frame - 1, cap).is_err());
    assert!(Groups::new_admitted(plan, frame, cap - 1).is_err());
    (admitted, reserved)
}

#[test]
fn tighter_new_plan_admission_does_not_reject_an_existing_empty_log() {
    let mut plan = super::groups::group_plan(1);
    let path = plan.operations[0].path.clone();
    let desired = plan.operations[0].desired.as_mut().unwrap();
    desired.xattrs.insert("user.padding".into(), Vec::new());
    let base = serde_json::to_vec(&Event::Accepted {
        index: 0,
        entry: Some(desired.clone()),
    })
    .unwrap()
    .len();
    desired
        .xattrs
        .insert("user.padding".into(), vec![0; (4096 - base) / 2]);
    let length = serde_json::to_vec(&Event::Accepted {
        index: 0,
        entry: Some(desired.clone()),
    })
    .unwrap()
    .len();
    assert!(length <= 4096 && length + 256 > 4096);
    plan.desired_guest.insert(path, desired.clone());
    let root = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(plan.clone()).unwrap();
    drop(store);
    let limits = Limits {
        max_frame_bytes: 4096,
        ..Limits::default()
    };
    assert!(
        ProgressStore::open(root.path(), &limits)
            .unwrap()
            .active
            .is_some()
    );
    let fresh = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(fresh.path(), &limits).unwrap();
    assert!(store.start(plan).is_err());
    assert!(store.active.is_none());
    assert!(!fresh.path().join("progress/active.json").exists());
    assert!(!fresh.path().join("progress/active.log").exists());
}

#[test]
fn record_encoding_preserves_the_existing_header_and_json_bytes() {
    let root = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(super::groups::group_plan(2)).unwrap();
    let events = [
        (
            Event::Intent { index: 0 },
            br#"{"type":"intent","index":0}"#.as_slice(),
        ),
        (
            Event::Accepted {
                index: 0,
                entry: None,
            },
            br#"{"type":"accepted","index":0,"entry":null}"#.as_slice(),
        ),
        (
            Event::Intent { index: 1 },
            br#"{"type":"intent","index":1}"#.as_slice(),
        ),
        (
            Event::Skipped { index: 1 },
            br#"{"type":"skipped","index":1}"#.as_slice(),
        ),
    ];
    let mut expected = Vec::new();
    for (index, (event, payload)) in events.into_iter().enumerate() {
        store.append(event).unwrap();
        let sequence = (index as u64 + 1).to_be_bytes();
        let mut hash = Sha256::new();
        hash.update(sequence);
        hash.update(payload);
        expected.extend((payload.len() as u32).to_be_bytes());
        expected.extend(sequence);
        expected.extend(hash.finalize());
        expected.extend(payload);
    }
    assert_eq!(
        std::fs::read(root.path().join("progress/active.log")).unwrap(),
        expected
    );
    drop(store);
    let store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    assert_eq!(store.active.as_ref().unwrap().durable, 4);
}

#[test]
fn actual_acknowledgement_is_bounded_after_small_plan_admission() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_frame_bytes: 4096,
        ..Limits::default()
    };
    let mut store = ProgressStore::open(root.path(), &limits).unwrap();
    store.start(plan()).unwrap();
    store.append(Event::Intent { index: 0 }).unwrap();
    let before = std::fs::read(root.path().join("progress/active.log")).unwrap();
    let mut accepted = entry();
    accepted
        .xattrs
        .insert("user.padding".into(), vec![255; 4096]);
    assert!(
        store
            .append_pending(Event::Accepted {
                index: 0,
                entry: Some(accepted)
            })
            .is_err()
    );
    let active = store.active.as_ref().unwrap();
    assert!(active.poisoned);
    assert_eq!(active.events.len(), 1);
    assert_eq!(active.durable, 1);
    assert_eq!(
        std::fs::read(root.path().join("progress/active.log")).unwrap(),
        before
    );
    drop(store);
    assert_eq!(
        ProgressStore::open(root.path(), &limits)
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .events
            .len(),
        1
    );
}

#[test]
fn rejected_cursor_does_not_write_or_poison_a_valid_log() {
    let root = tempfile::tempdir().unwrap();
    let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
    store.start(plan()).unwrap();
    assert!(
        store
            .append_pending(Event::Accepted {
                index: 0,
                entry: None
            })
            .is_err()
    );
    let active = store.active.as_ref().unwrap();
    assert!(!active.poisoned);
    assert!(active.events.is_empty());
    assert_eq!(active.bytes, 0);
    assert_eq!(active.log.metadata().unwrap().len(), 0);
    store.append(Event::Intent { index: 0 }).unwrap();
    store
        .append(Event::Accepted {
            index: 0,
            entry: Some(entry()),
        })
        .unwrap();
}

#[test]
fn append_and_flush_revalidate_size_permissions_and_link_count() {
    for flush in [false, true] {
        for corruption in ["size", "permissions", "links"] {
            let root = tempfile::tempdir().unwrap();
            let mut store = ProgressStore::open(root.path(), &Limits::default()).unwrap();
            store.start(plan()).unwrap();
            if flush {
                store.append_pending(Event::Intent { index: 0 }).unwrap();
            }
            let log = root.path().join("progress/active.log");
            match corruption {
                "size" => std::fs::OpenOptions::new()
                    .append(true)
                    .open(&log)
                    .unwrap()
                    .write_all(b"extra")
                    .unwrap(),
                "permissions" => {
                    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o640)).unwrap()
                }
                "links" => std::fs::hard_link(&log, root.path().join("alias")).unwrap(),
                _ => unreachable!(),
            }
            let before = std::fs::read(&log).unwrap();
            let result = if flush {
                store.flush()
            } else {
                store.append_pending(Event::Intent { index: 0 })
            };
            assert!(result.is_err());
            let active = store.active.as_ref().unwrap();
            assert!(active.poisoned);
            assert_eq!(active.failed_flush, flush);
            assert_eq!(active.durable, 0);
            assert_eq!(active.events.len(), usize::from(flush));
            assert_eq!(std::fs::read(&log).unwrap(), before);
        }
    }
}
