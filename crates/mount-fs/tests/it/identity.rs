use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions};
use std::path::Path;

fn endpoint(path: &Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, Limits::default(), Permissions::default())
        .unwrap()
        .with_root_identity()
        .unwrap()
}

#[test]
fn guest_root_identity_survives_reconnect_and_changes_with_replaced_directory() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("keep"), b"host data").unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut host = endpoint(source.path());
    let mut first = endpoint(guest.path());
    coordinator
        .synchronize("vm", &mut host, &mut first, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        first.tree_identity(),
        endpoint(guest.path()).tree_identity()
    );
    let replacement = tempfile::tempdir().unwrap();
    let mut fresh = endpoint(replacement.path());
    assert_ne!(first.tree_identity(), fresh.tree_identity());
    coordinator
        .synchronize("vm", &mut host, &mut fresh, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        std::fs::read(source.path().join("keep")).unwrap(),
        b"host data"
    );
    assert_eq!(
        std::fs::read(replacement.path().join("keep")).unwrap(),
        b"host data"
    );
}
