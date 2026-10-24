mod support;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits};
use support::Memory;

#[test]
fn failed_capture_attempts_do_not_advance_sync_progress() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().file("a", b"v1");
    let mut guest = Memory::with_identity("g");
    let first = c
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.write("a", b"v2");
    source.fail_reads = true;
    for _ in 0..3 {
        c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap_err();
        assert_eq!(c.revision(), first);
    }
    source.fail_reads = false;
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(c.revision(), first + 1);
    assert_eq!(guest.content("a"), Some(&b"v2"[..]));
}

#[test]
fn deletions_do_not_read_displaced_content() {
    let state = tempfile::tempdir().unwrap();
    let limits = Limits {
        ..Limits::default()
    };
    let mut c = Coordinator::open(state.path(), limits, ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().file("dataset", &[7; 100]);
    let mut guest = Memory::with_identity("g");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    guest.manifest.clear();
    source.fail_reads = true;
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(!source.has("dataset"));
    source.fail_reads = false;
    source.write("next", b"x");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(guest.has("next"));
}
