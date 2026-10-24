use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, EntryKind, Limits, Permissions, RelativePath,
};
use std::{
    os::unix::{ffi::OsStrExt, fs::symlink, net::UnixListener},
    path::Path,
};

fn endpoint(root: &Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, Limits::default(), Permissions::default()).unwrap()
}

fn path(bytes: &[u8]) -> RelativePath {
    RelativePath::new(bytes).unwrap()
}

#[test]
fn absolute_links_converge_portably_in_both_directions_and_after_reopen() {
    for direction in [Direction::HostToVm, Direction::VmToHost] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let guest = temp.path().join("guest");
        for root in [&source, &guest] {
            std::fs::create_dir(root).unwrap();
        }
        let (origin, destination) = if direction == Direction::HostToVm {
            (&source, &guest)
        } else {
            (&guest, &source)
        };
        std::fs::create_dir(origin.join("dir")).unwrap();
        std::fs::write(origin.join("data"), b"payload").unwrap();
        std::fs::write(origin.join("dir/other"), b"second").unwrap();
        let _socket = UnixListener::bind(origin.join("service.sock")).unwrap();
        let links = [
            ("file-link", "data", "data"),
            ("directory-link", "dir", "dir"),
            ("root-link", "", "."),
            ("dir/root-link", "", ".."),
            ("dir/file-link", "data", "../data"),
            ("dangling-link", "missing", "missing"),
            ("socket-link", "service.sock", "service.sock"),
            ("chain", "file-link", "file-link"),
            ("dir/chain", "file-link", "../file-link"),
        ];
        for (name, target, _) in links {
            symlink(origin.join(target), origin.join(name)).unwrap();
        }
        symlink("file-link", origin.join("relative-chain")).unwrap();
        let state = temp.path().join("state");
        let mut source_endpoint = endpoint(&source);
        let mut guest_endpoint = endpoint(&guest);
        let mut coordinator =
            Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
        coordinator
            .synchronize("vm", &mut source_endpoint, &mut guest_endpoint, direction)
            .unwrap();
        let revision = coordinator.revision();
        for (name, target, portable) in links {
            assert_eq!(
                std::fs::read_link(origin.join(name)).unwrap(),
                origin.join(target)
            );
            assert_eq!(
                std::fs::read_link(destination.join(name)).unwrap(),
                Path::new(portable)
            );
        }
        for name in [
            "file-link",
            "relative-chain",
            "chain",
            "dir/chain",
            "dir/file-link",
        ] {
            assert_eq!(std::fs::read(destination.join(name)).unwrap(), b"payload");
        }
        assert_eq!(
            std::fs::read(destination.join("directory-link/other")).unwrap(),
            b"second"
        );
        assert_eq!(
            std::fs::read(destination.join("root-link/data")).unwrap(),
            b"payload"
        );
        assert!(std::fs::symlink_metadata(destination.join("service.sock")).is_err());
        for _ in 0..2 {
            coordinator
                .synchronize("vm", &mut source_endpoint, &mut guest_endpoint, direction)
                .unwrap();
            assert_eq!(coordinator.revision(), revision);
        }
        drop((coordinator, source_endpoint, guest_endpoint));
        let mut coordinator =
            Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut source_endpoint = endpoint(&source);
        let mut guest_endpoint = endpoint(&guest);
        coordinator
            .synchronize("vm", &mut source_endpoint, &mut guest_endpoint, direction)
            .unwrap();
        assert_eq!(coordinator.revision(), revision);
        std::fs::remove_file(origin.join("file-link")).unwrap();
        symlink(origin.join("dir/other"), origin.join("file-link")).unwrap();
        coordinator
            .synchronize("vm", &mut source_endpoint, &mut guest_endpoint, direction)
            .unwrap();
        assert_eq!(
            std::fs::read_link(destination.join("file-link")).unwrap(),
            Path::new("dir/other")
        );
        assert_eq!(
            std::fs::read(destination.join("relative-chain")).unwrap(),
            b"second"
        );
    }
}

#[test]
fn inherited_root_needs_a_trusted_spelling_and_never_exports_the_private_alias() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("data"), b"private contents").unwrap();
    symlink("/public/project/data", root.path().join("link")).unwrap();
    symlink(root.path().join("data"), root.path().join("private-alias")).unwrap();
    let mut endpoint = FilesystemEndpoint::from_directory(
        std::fs::File::open(root.path()).unwrap().into(),
        Limits::default(),
        Permissions::default(),
    )
    .unwrap();
    assert!(!endpoint.scan().unwrap().contains_key(&path(b"link")));
    assert!(endpoint.scan_issues().iter().any(|issue| {
        issue
            .message
            .contains("cannot verify that this absolute target")
    }));
    let mut endpoint = endpoint
        .with_link_root(Path::new("/public/project"))
        .unwrap();
    let manifest = endpoint.scan().unwrap();
    assert_eq!(
        manifest[&path(b"link")].kind,
        EntryKind::Symlink {
            target: b"data".to_vec()
        }
    );
    assert!(!manifest.contains_key(&path(b"private-alias")));
    let mut output = Vec::new();
    endpoint
        .read(&path(b"data"), &manifest[&path(b"data")], &mut output)
        .unwrap();
    assert_eq!(output, b"private contents");
}

#[test]
fn a_moved_root_keeps_its_pinned_authority_and_original_logical_spelling() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original");
    let moved = temp.path().join("moved");
    std::fs::create_dir(&original).unwrap();
    std::fs::write(original.join("data"), b"authorized").unwrap();
    symlink(original.join("data"), original.join("link")).unwrap();
    let mut endpoint = endpoint(&original);
    std::fs::rename(&original, &moved).unwrap();
    std::fs::create_dir(&original).unwrap();
    std::fs::write(original.join("data"), b"outside replacement").unwrap();
    let manifest = endpoint.scan().unwrap();
    assert_eq!(
        manifest[&path(b"link")].kind,
        EntryKind::Symlink {
            target: b"data".to_vec()
        }
    );
    let mut output = Vec::new();
    endpoint
        .read(&path(b"data"), &manifest[&path(b"data")], &mut output)
        .unwrap();
    assert_eq!(output, b"authorized");
    assert_eq!(
        std::fs::read(original.join("data")).unwrap(),
        b"outside replacement"
    );
    assert_eq!(
        std::fs::read_link(moved.join("link")).unwrap(),
        original.join("data")
    );
}

#[test]
fn non_utf8_absolute_target_bytes_round_trip() {
    let root = tempfile::tempdir().unwrap();
    let name = std::ffi::OsStr::from_bytes(b"non-utf8-\xff");
    std::fs::write(root.path().join(name), b"bytes").unwrap();
    symlink(root.path().join(name), root.path().join("link")).unwrap();
    let mut endpoint = endpoint(root.path());
    assert_eq!(
        endpoint.scan().unwrap()[&path(b"link")].kind,
        EntryKind::Symlink {
            target: name.as_bytes().to_vec()
        }
    );
}
