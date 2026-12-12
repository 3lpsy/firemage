use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, FilteredEndpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions};

fn endpoint(path: &std::path::Path) -> FilteredEndpoint<FilesystemEndpoint> {
    let ignore = ["node_modules".to_string()];
    let inner = FilesystemEndpoint::open(path, Limits::default(), Permissions::default())
        .unwrap()
        .with_ignores(&ignore)
        .unwrap();
    FilteredEndpoint::new(inner, &ignore).unwrap()
}

#[test]
fn removing_a_directory_with_ignored_children_keeps_it_and_keeps_syncing() {
    let root = tempfile::tempdir().unwrap();
    let (source, guest) = (root.path().join("source"), root.path().join("guest"));
    std::fs::create_dir_all(source.join("pkg")).unwrap();
    std::fs::write(source.join("pkg/index.js"), b"code").unwrap();
    std::fs::create_dir_all(guest.join("pkg/node_modules/dep")).unwrap();
    std::fs::write(guest.join("pkg/node_modules/dep/index.js"), b"dep").unwrap();
    let (mut s, mut g) = (endpoint(&source), endpoint(&guest));
    let mut c = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(guest.join("pkg/index.js").exists());
    std::fs::remove_dir_all(source.join("pkg")).unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(!guest.join("pkg/index.js").exists());
    assert!(guest.join("pkg/node_modules/dep/index.js").exists());
    std::fs::write(source.join("next"), b"later").unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(guest.join("next").exists());
    assert!(!source.join("pkg").exists());
}
