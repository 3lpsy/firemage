mod support;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits};
use support::Memory;

#[test]
fn a_different_source_directory_is_refused_until_rebound() {
    let state = tempfile::tempdir().unwrap();
    let open = || Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins);
    let mut c = open().unwrap();
    // With no baselines yet, switching directories risks nothing and is accepted.
    c.ensure_source_identity(Some("scratch"), false).unwrap();
    c.ensure_source_identity(Some("project"), false).unwrap();
    let mut project = Memory::default().file("main.rs", b"code");
    let mut guest = Memory::with_identity("vm");
    c.synchronize("vm", &mut project, &mut guest, Direction::Bidirectional)
        .unwrap();
    drop(c);
    let mut c = open().unwrap();
    c.ensure_source_identity(Some("project"), false).unwrap();
    let error = c.ensure_source_identity(Some("empty"), false).unwrap_err();
    assert!(error.to_string().contains("--rebind"));
    c.ensure_source_identity(None, false).unwrap_err();
    // Rebinding starts over: the empty directory receives the VM's files, the VM loses none.
    c.ensure_source_identity(Some("empty"), true).unwrap();
    let mut empty = Memory::default();
    c.synchronize("vm", &mut empty, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.content("main.rs"), Some(&b"code"[..]));
    assert_eq!(empty.content("main.rs"), Some(&b"code"[..]));
    drop(c);
    open()
        .unwrap()
        .ensure_source_identity(Some("empty"), false)
        .unwrap();
}
