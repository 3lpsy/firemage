mod support;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, EntryKind, Limits};
use serde_json::json;
use support::{Memory, file_entry, path};

#[test]
fn legacy_archive_cleanup_preserves_pending_content_until_reconciliation() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut host = Memory::default().file("file", b"current");
    let mut guest = Memory::with_identity("guest");
    coordinator
        .synchronize("vm", &mut host, &mut guest, Direction::Bidirectional)
        .unwrap();
    drop(coordinator);
    let archived = file_entry(b"archived");
    let pending = file_entry(b"pending");
    let EntryKind::File {
        digest: old_digest, ..
    } = archived.kind
    else {
        unreachable!()
    };
    let EntryKind::File {
        digest: pending_digest,
        ..
    } = pending.kind
    else {
        unreachable!()
    };
    let objects = root.path().join("objects");
    std::fs::write(objects.join(hex::encode(old_digest)), b"archived").unwrap();
    std::fs::write(objects.join(hex::encode(pending_digest)), b"pending").unwrap();
    let journal_path = root.path().join("journal.json");
    let mut journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&journal_path).unwrap()).unwrap();
    journal["history"] = json!([{ "id": 0, "revision": 0, "path": path("file"), "entry": archived, "side": "source" }]);
    journal["next_history_id"] = json!(1);
    journal["pending"] = json!({ "revision": 2, "attachment": "vm", "pinned": [pending_digest] });
    std::fs::write(&journal_path, serde_json::to_vec(&journal).unwrap()).unwrap();
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    assert!(!objects.join(hex::encode(old_digest)).exists());
    assert!(objects.join(hex::encode(pending_digest)).exists());
    let journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(journal_path).unwrap()).unwrap();
    assert!(journal.get("history").is_none());
    coordinator
        .synchronize("vm", &mut host, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(std::fs::read_dir(objects).unwrap().count(), 0);
    assert_eq!(guest.content("file"), Some(&b"current"[..]));
}

#[test]
fn successful_updates_collect_staged_content_without_reading_displaced_versions() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_file_bytes: 16,
        max_total_bytes: 16,
        ..Limits::default()
    };
    let mut coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    let mut host = Memory::default().file("file", b"original");
    let mut guest = Memory::with_identity("guest");
    guest.fail_reads = true;
    for contents in [b"original".as_slice(), b"updated", b"final"] {
        host.write("file", contents);
        coordinator
            .synchronize("vm", &mut host, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert_eq!(guest.content("file"), Some(contents));
        assert_eq!(
            std::fs::read_dir(root.path().join("objects"))
                .unwrap()
                .count(),
            0
        );
    }
}
