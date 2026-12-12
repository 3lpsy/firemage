#![allow(unsafe_code)]
use super::{PackStore, format, index, maintenance_record};
use firemage_mount_types::Digest;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

fn store() -> (tempfile::TempDir, PackStore) {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("objects")).unwrap();
    let store = PackStore::open(root.path(), 1000).unwrap();
    (root, store)
}
fn add(store: &mut PackStore, bytes: &[u8]) -> Digest {
    let digest = Sha256::digest(bytes).into();
    store
        .capture(digest, bytes.len() as u64, None, |file| {
            file.write_all(bytes)
        })
        .unwrap();
    digest
}
fn read(store: &PackStore, digest: Digest, size: u64) -> Vec<u8> {
    let (mut file, offset) = store.open_member(&digest, size).unwrap();
    super::verify_file(&mut file, offset, size, digest, None).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    let mut bytes = Vec::new();
    file.take(size).read_to_end(&mut bytes).unwrap();
    bytes
}
fn private_write(path: &std::path::Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn pack_roundtrip_is_bounded_and_detects_payload_and_index_corruption() {
    let (root, mut store) = store();
    let first = add(&mut store, b"alpha");
    let second = add(&mut store, b"bravo");
    store.seal(None).unwrap();
    let id = store.first_id().unwrap();
    let path = store.path(id, ".pack");
    assert_eq!(
        File::open(&path).unwrap().metadata().unwrap().len(),
        32 + 10 + 96 + 64
    );
    drop(store);
    let store = PackStore::open(root.path(), 1000).unwrap();
    assert_eq!(read(&store, first, 5), b"alpha");
    assert_eq!(read(&store, second, 5), b"bravo");
    assert!(store.open_member(&first, 6).is_err());
    let original = std::fs::read(&path).unwrap();
    let mut corrupt = original.clone();
    corrupt[32] ^= 1;
    std::fs::write(&path, &corrupt).unwrap();
    let store = PackStore::open(root.path(), 1000).unwrap();
    let (mut file, offset) = store.open_member(&first, 5).unwrap();
    assert!(super::verify_file(&mut file, offset, 5, first, None).is_err());
    for index in [0, 12, 16, 42, original.len() - 1] {
        let mut corrupt = original.clone();
        corrupt[index] ^= 1;
        std::fs::write(&path, &corrupt).unwrap();
        assert!(PackStore::open(root.path(), 1000).is_err(), "byte {index}");
    }
    std::fs::write(&path, &original[..original.len() - 1]).unwrap();
    assert!(PackStore::open(root.path(), 1000).is_err());
}

#[test]
fn checked_index_rejects_overlapping_ranges_even_with_valid_checksum() {
    let (root, mut store) = store();
    add(&mut store, b"alpha");
    add(&mut store, b"bravo");
    store.seal(None).unwrap();
    let id = store.first_id().unwrap();
    let mut members = store.packs[&id].members.clone();
    members[1].offset = members[0].offset;
    let mut bytes = format::header(id).to_vec();
    bytes.extend_from_slice(b"alphabravo");
    bytes.extend_from_slice(&format::trailer(id, &members, 10));
    std::fs::write(store.path(id, ".pack"), bytes).unwrap();
    assert!(PackStore::open(root.path(), 1000).is_err());
}

#[test]
fn member_and_payload_bounds_seal_without_unbounded_buffers() {
    let (_root, mut store) = store();
    assert!(!store.is_admissible(0));
    assert!(!store.is_admissible(format::MAX_SMALL + 1));
    for value in 0..128 {
        add(&mut store, &vec![value; format::MAX_SMALL as usize]);
    }
    assert!(store.packs.is_empty());
    assert_eq!(store.pending.as_ref().unwrap().payload, format::MAX_PAYLOAD);
    add(&mut store, b"next");
    assert_eq!(store.packs.len(), 1);
    assert_eq!(
        store.packs.values().next().unwrap().bytes,
        format::MAX_PACK_BYTES
    );
    assert_eq!(store.pending.as_ref().unwrap().members.len(), 1);
    store.limit = store.locations.len() + 1;
    assert!(!store.is_admissible(1));
}

#[test]
fn failed_member_rolls_back_before_completed_prefix_is_sealed() {
    let (root, mut store) = store();
    let digest = add(&mut store, b"complete");
    let failed = Sha256::digest(b"incomplete").into();
    assert!(
        store
            .capture(failed, 10, None, |file| {
                file.write_all(b"incom")?;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            })
            .is_err()
    );
    assert!(!store.is_present(&failed));
    store.seal(None).unwrap();
    drop(store);
    let store = PackStore::open(root.path(), 1000).unwrap();
    assert_eq!(read(&store, digest, 8), b"complete");
    assert!(!store.is_present(&failed));
}

#[test]
fn failed_pack_publication_keeps_completed_payload_for_checked_retry() {
    let (root, mut store) = store();
    let context =
        crate::OperationContext::new(&firemage_mount_types::Limits::default(), None).unwrap();
    let digest = add(&mut store, b"complete");
    let id = store.pending.as_ref().unwrap().id;
    let destination = store.path(id, ".pack");
    std::fs::create_dir(&destination).unwrap();
    assert!(store.seal(Some(&context)).is_err());
    let metrics = context.activity().unwrap().metrics;
    assert_eq!(metrics.recovery_pack_file_flushes, 1);
    assert_eq!(metrics.recovery_packs_created, 0);
    assert_eq!(metrics.recovery_pack_members, 0);
    assert!(store.pending.is_some());
    assert!(store.locations.is_empty());
    assert!(store.open_member(&digest, 8).is_err());
    assert!(store.path(id, ".next").is_file());
    std::fs::remove_dir(destination).unwrap();
    store.seal(Some(&context)).unwrap();
    let metrics = context.activity().unwrap().metrics;
    assert_eq!(metrics.recovery_pack_file_flushes, 2);
    assert_eq!(metrics.recovery_packs_created, 1);
    assert_eq!(metrics.recovery_pack_members, 1);
    File::open(root.path().join("objects"))
        .unwrap()
        .sync_all()
        .unwrap();
    drop(store);
    let store = PackStore::open(root.path(), 1000).unwrap();
    assert_eq!(read(&store, digest, 8), b"complete");
}

#[test]
fn private_readers_reject_fifo_symlink_hardlink_and_special_mode() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
    }
    let (root, _store) = store();
    let path = root.path().join("objects/test");
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { mkfifo(name.as_ptr(), 0o600) }, 0);
    assert!(index::private_file(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    assert!(index::private_file(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    private_write(&path, b"data");
    let alias = path.with_extension("alias");
    std::fs::hard_link(&path, &alias).unwrap();
    assert!(index::private_file(&path).is_err());
    std::fs::remove_file(alias).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4600)).unwrap();
    assert!(index::private_file(&path).is_err());
}

#[test]
fn selective_collection_never_opens_unrelated_packs_or_drops_live_members() {
    let (_root, mut store) = store();
    let first = add(&mut store, b"first");
    let second = add(&mut store, b"second");
    store.seal(None).unwrap();
    let unrelated = add(&mut store, b"unrelated");
    store.seal(None).unwrap();
    let unrelated_id = store.locations[&unrelated].0;
    let path = store.path(unrelated_id, ".pack");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    let candidates = BTreeSet::from([first]);
    assert_eq!(
        store
            .collect_candidates(&candidates, &|d| d == &second)
            .unwrap()
            .0,
        0
    );
    assert_eq!(read(&store, second, 6), b"second");
    let (removed, members) = store.collect_candidates(&candidates, &|_| false).unwrap();
    assert!(removed > 0);
    assert_eq!(members, BTreeSet::from([first, second]));
    assert!(path.exists());
    assert!(store.is_present(&unrelated));
}

#[test]
fn maintenance_reopens_after_each_copy_and_pack_removal_boundary() {
    for copied in 0..=3 {
        let (root, mut store) = store();
        let first = add(&mut store, b"first");
        let second = add(&mut store, b"second");
        store.seal(None).unwrap();
        let id = store.first_id().unwrap();
        let pack = &store.packs[&id];
        let record = maintenance_record::Record {
            id,
            checksum: pack.checksum,
            members: pack.members.iter().map(|m| (m.digest, m.size)).collect(),
        };
        crate::storage::write_encoded(
            &store.root.join(maintenance_record::RECORD_NAME),
            &record.encode(),
            maintenance_record::RECORD_MAX,
        )
        .unwrap();
        if copied >= 1 {
            private_write(&store.root.join(hex::encode(first)), b"first");
        }
        if copied >= 2 {
            private_write(&store.root.join(hex::encode(second)), b"second");
        }
        if copied == 3 {
            std::fs::remove_file(store.path(id, ".pack")).unwrap();
        }
        drop(store);
        let mut store = PackStore::open(root.path(), 1000).unwrap();
        assert!(
            store
                .resume_maintenance(&|d| d == &first || d == &second, None)
                .unwrap()
                .is_some()
        );
        assert!(store.is_empty());
        assert_eq!(
            std::fs::read(store.root.join(hex::encode(first))).unwrap(),
            b"first"
        );
        assert_eq!(
            std::fs::read(store.root.join(hex::encode(second))).unwrap(),
            b"second"
        );
        assert!(!store.root.join(maintenance_record::RECORD_NAME).exists());
    }
}

#[test]
fn evacuation_failure_preserves_the_pack_and_bounded_recovery_record() {
    let (_root, mut store) = store();
    let first = add(&mut store, b"first");
    let second = add(&mut store, b"second");
    store.seal(None).unwrap();
    let id = store.first_id().unwrap();
    private_write(&store.root.join(hex::encode(second)), b"wrong!");
    assert!(store.evacuate(id, &|_| true, None).is_err());
    assert!(store.path(id, ".pack").exists());
    assert!(store.root.join(maintenance_record::RECORD_NAME).exists());
    assert_eq!(read(&store, first, 5), b"first");
    assert_eq!(read(&store, second, 6), b"second");
}

#[test]
fn quota_pressure_returns_mixed_pack_to_loose_storage_within_existing_budget() {
    use firemage_mount_types::{ConflictPolicy, Limits};
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_file_bytes: super::MAINTENANCE_RESERVE,
        max_total_bytes: super::MAINTENANCE_RESERVE,
        ..Limits::default()
    };
    let mut coordinator =
        crate::Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let first = {
        let mut packs = coordinator.packs.borrow_mut();
        let cost = packs.capture_cost(5);
        let digest = add(&mut packs, b"first");
        coordinator.add_content_bytes(cost).unwrap();
        let cost = packs.capture_cost(6);
        add(&mut packs, b"second");
        coordinator.add_content_bytes(cost).unwrap();
        digest
    };
    coordinator.journal.staging.insert(
        "owner".into(),
        crate::staging_pins::StagingPins {
            source_identity: None,
            guest_identity: None,
            generation: 0,
            plan_digest: [0; 32],
            digests: BTreeSet::from([first]),
        },
    );
    coordinator.persist().unwrap();
    let filler = File::create(root.path().join("objects/unknown-retained")).unwrap();
    filler
        .set_len(
            limits.max_total_bytes * 2
                - super::MAINTENANCE_RESERVE
                - coordinator.object_bytes.get()
                - 1024,
        )
        .unwrap();
    coordinator
        .object_bytes
        .set(crate::Coordinator::measure_object_bytes(root.path()).unwrap());
    assert!(!coordinator.is_pack_space_available(2048));
    coordinator.ensure_object_space(2048).unwrap();
    assert!(coordinator.packs.borrow().is_empty());
    assert_eq!(
        std::fs::read(root.path().join("objects").join(hex::encode(first))).unwrap(),
        b"first"
    );
    assert!(coordinator.object_bytes.get() + 2048 <= limits.max_total_bytes * 2);
    assert!(!root.path().join("objects/_pack-maintenance").exists());
}

#[test]
fn pending_small_pack_is_evacuated_before_a_large_loose_capture() {
    use firemage_mount_types::{ConflictPolicy, Limits};
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_file_bytes: 4 * 1024 * 1024,
        max_total_bytes: 5 * 1024 * 1024,
        ..Limits::default()
    };
    let mut coordinator =
        crate::Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    let payload = vec![7; 1024];
    let digest = {
        let mut packs = coordinator.packs.borrow_mut();
        let cost = packs.capture_cost(payload.len() as u64);
        let digest = add(&mut packs, &payload);
        coordinator.add_content_bytes(cost).unwrap();
        digest
    };
    coordinator.journal.staging.insert(
        "owner".into(),
        crate::staging_pins::StagingPins {
            source_identity: None,
            guest_identity: None,
            generation: 0,
            plan_digest: [0; 32],
            digests: BTreeSet::from([digest]),
        },
    );
    assert!(coordinator.packs.borrow().first_id().is_none());
    coordinator.ensure_object_space(4 * 1024 * 1024).unwrap();
    assert!(coordinator.packs.borrow().is_empty());
    assert_eq!(
        std::fs::read(root.path().join("objects").join(hex::encode(digest))).unwrap(),
        payload
    );
    assert_eq!(coordinator.object_bytes.get(), 1024);
}
