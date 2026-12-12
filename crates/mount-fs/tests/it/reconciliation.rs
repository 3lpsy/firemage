#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions};

#[test]
fn initial_population_conflicts_deletion_and_reconnect_converge() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    let state = root.path().join("state");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("host"), b"host").unwrap();
    std::fs::write(guest.join("guest"), b"guest").unwrap();
    let mut s =
        FilesystemEndpoint::open(&source, Limits::default(), Permissions::default()).unwrap();
    let mut g =
        FilesystemEndpoint::open(&guest, Limits::default(), Permissions::default()).unwrap();
    let mut coordinator =
        Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    assert_eq!(
        coordinator
            .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
            .unwrap(),
        1
    );
    assert_eq!(std::fs::read(source.join("guest")).unwrap(), b"guest");
    assert_eq!(std::fs::read(guest.join("host")).unwrap(), b"host");
    std::fs::write(source.join("host"), b"source-change").unwrap();
    std::fs::write(guest.join("host"), b"guest-change").unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert_eq!(std::fs::read(guest.join("host")).unwrap(), b"source-change");
    drop(coordinator);
    let mut coordinator =
        Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    std::fs::remove_file(guest.join("guest")).unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(!source.join("guest").exists());
}

#[test]
fn two_guests_converge_through_shared_source() {
    let root = tempfile::tempdir().unwrap();
    let paths = [
        root.path().join("source"),
        root.path().join("one"),
        root.path().join("two"),
    ];
    for path in &paths {
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("file"), b"initial").unwrap();
    }
    let mut endpoints: Vec<_> = paths
        .iter()
        .map(|p| FilesystemEndpoint::open(p, Limits::default(), Permissions::default()).unwrap())
        .collect();
    let mut source = endpoints.remove(0);
    let mut one = endpoints.remove(0);
    let mut two = endpoints.remove(0);
    let mut coordinator = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::VmWins,
    )
    .unwrap();
    coordinator
        .synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    coordinator
        .synchronize("two", &mut source, &mut two, Direction::Bidirectional)
        .unwrap();
    std::fs::write(paths[1].join("file"), b"one").unwrap();
    std::fs::write(paths[2].join("file"), b"two").unwrap();
    coordinator
        .synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    coordinator
        .synchronize("two", &mut source, &mut two, Direction::Bidirectional)
        .unwrap();
    coordinator
        .synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    for path in &paths {
        assert_eq!(std::fs::read(path.join("file")).unwrap(), b"two");
    }
}

#[test]
fn preserves_internal_hardlink_groups() {
    use std::os::unix::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("one"), b"linked").unwrap();
    std::fs::hard_link(source.join("one"), source.join("two")).unwrap();
    std::fs::hard_link(source.join("one"), source.join("three")).unwrap();
    let mut s =
        FilesystemEndpoint::open(&source, Limits::default(), Permissions::default()).unwrap();
    let mut g =
        FilesystemEndpoint::open(&guest, Limits::default(), Permissions::default()).unwrap();
    let mut coordinator = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    let inode = std::fs::metadata(guest.join("one")).unwrap().ino();
    assert_eq!(inode, std::fs::metadata(guest.join("two")).unwrap().ino());
    assert_eq!(inode, std::fs::metadata(guest.join("three")).unwrap().ino());
    std::fs::write(source.join("one"), b"changed").unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert_eq!(std::fs::read(guest.join("two")).unwrap(), b"changed");
    assert_eq!(
        std::fs::metadata(guest.join("one")).unwrap().ino(),
        std::fs::metadata(guest.join("three")).unwrap().ino()
    );
    std::fs::remove_file(source.join("one")).unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(!guest.join("one").exists());
    assert_eq!(
        std::fs::metadata(guest.join("two")).unwrap().ino(),
        std::fs::metadata(guest.join("three")).unwrap().ino()
    );
    let revision = coordinator.revision();
    assert_eq!(
        coordinator
            .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
            .unwrap(),
        revision
    );
    std::fs::create_dir(source.join("a")).unwrap();
    std::fs::write(source.join("a/leader"), b"cross-directory").unwrap();
    std::fs::hard_link(source.join("a/leader"), source.join("z-follower")).unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    std::fs::remove_dir_all(source.join("a")).unwrap();
    std::fs::remove_file(source.join("z-follower")).unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert!(!guest.join("a").exists());
    assert!(!guest.join("z-follower").exists());
}

#[test]
fn directory_deletion_conflicts_with_changed_descendant_as_one_tree() {
    for policy in [ConflictPolicy::HostWins, ConflictPolicy::VmWins] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let guest = root.path().join("guest");
        for path in [&source, &guest] {
            std::fs::create_dir_all(path.join("dir")).unwrap();
            std::fs::write(path.join("dir/file"), b"old").unwrap();
        }
        let mut s =
            FilesystemEndpoint::open(&source, Limits::default(), Permissions::default()).unwrap();
        let mut g =
            FilesystemEndpoint::open(&guest, Limits::default(), Permissions::default()).unwrap();
        let mut c =
            Coordinator::open(&root.path().join("state"), Limits::default(), policy).unwrap();
        c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
            .unwrap();
        std::fs::remove_dir_all(source.join("dir")).unwrap();
        std::fs::write(guest.join("dir/file"), b"edited").unwrap();
        c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
            .unwrap();
        if policy == ConflictPolicy::HostWins {
            assert!(!guest.join("dir").exists());
        } else {
            assert_eq!(std::fs::read(source.join("dir/file")).unwrap(), b"edited");
        }
    }
}

#[test]
fn later_vm_directory_delete_overrides_prior_vm_child_edit_without_orphans() {
    let root = tempfile::tempdir().unwrap();
    let paths = [
        root.path().join("source"),
        root.path().join("one"),
        root.path().join("two"),
    ];
    for path in &paths {
        std::fs::create_dir_all(path.join("dir")).unwrap();
        std::fs::write(path.join("dir/file"), b"old").unwrap();
    }
    let mut endpoints: Vec<_> = paths
        .iter()
        .map(|p| FilesystemEndpoint::open(p, Limits::default(), Permissions::default()).unwrap())
        .collect();
    let mut source = endpoints.remove(0);
    let mut one = endpoints.remove(0);
    let mut two = endpoints.remove(0);
    let mut c = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    c.synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    c.synchronize("two", &mut source, &mut two, Direction::Bidirectional)
        .unwrap();
    std::fs::write(paths[1].join("dir/file"), b"vm-one").unwrap();
    c.synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    std::fs::remove_dir_all(paths[2].join("dir")).unwrap();
    c.synchronize("two", &mut source, &mut two, Direction::Bidirectional)
        .unwrap();
    assert!(!paths[0].join("dir").exists());
    c.synchronize("one", &mut source, &mut one, Direction::Bidirectional)
        .unwrap();
    assert!(!paths[1].join("dir").exists());
}

#[test]
fn different_endpoint_permissions_keep_stable_paired_baselines() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("file"), b"content").unwrap();
    std::fs::set_permissions(source.join("file"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let file = std::fs::File::open(source.join("file")).unwrap();
    use std::os::fd::AsRawFd;
    assert_eq!(
        unsafe {
            libc::fsetxattr(
                file.as_raw_fd(),
                c"user.note".as_ptr(),
                b"note".as_ptr().cast(),
                4,
                0,
            )
        },
        0
    );
    std::fs::hard_link(source.join("file"), source.join("linked")).unwrap();
    let mut host = FilesystemEndpoint::open(
        &source,
        Limits::default(),
        Permissions {
            xattrs: vec!["user.note".into()],
            ..Permissions::default()
        },
    )
    .unwrap();
    let mut vm = FilesystemEndpoint::open(
        &guest,
        Limits::default(),
        Permissions {
            file_mode: 0o600,
            directory_mode: 0o700,
            ..Permissions::default()
        },
    )
    .unwrap();
    let mut coordinator = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    let revision = coordinator
        .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
        .unwrap();
    for _ in 0..3 {
        assert_eq!(
            coordinator
                .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
                .unwrap(),
            revision
        );
    }
    assert_eq!(
        std::fs::metadata(source.join("file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert_eq!(
        std::fs::metadata(guest.join("file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn initial_shared_attachment_obeys_policy_after_another_vm_committed() {
    let root = tempfile::tempdir().unwrap();
    for name in ["source", "first", "second"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    std::fs::write(root.path().join("source/file"), b"initial").unwrap();
    let limits = Limits::default();
    let mut source = FilesystemEndpoint::open(
        &root.path().join("source"),
        limits.clone(),
        Permissions::default(),
    )
    .unwrap();
    let mut first = FilesystemEndpoint::open(
        &root.path().join("first"),
        limits.clone(),
        Permissions::default(),
    )
    .unwrap();
    let mut second = FilesystemEndpoint::open(
        &root.path().join("second"),
        limits.clone(),
        Permissions::default(),
    )
    .unwrap();
    let mut coordinator =
        Coordinator::open(&root.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("first", &mut source, &mut first, Direction::Bidirectional)
        .unwrap();
    std::fs::write(root.path().join("first/file"), b"accepted VM content").unwrap();
    coordinator
        .synchronize("first", &mut source, &mut first, Direction::Bidirectional)
        .unwrap();
    std::fs::write(root.path().join("second/file"), b"template content").unwrap();
    coordinator
        .synchronize("second", &mut source, &mut second, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        std::fs::read(root.path().join("second/file")).unwrap(),
        b"accepted VM content"
    );
    assert_eq!(
        std::fs::read(root.path().join("source/file")).unwrap(),
        b"accepted VM content"
    );
}
