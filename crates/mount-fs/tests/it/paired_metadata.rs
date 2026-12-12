#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions, RelativePath};
use std::os::{
    fd::AsRawFd,
    unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
};

#[test]
fn unrelated_guest_changes_preserve_accepted_guest_xattrs_and_inode() {
    for direction in [Direction::VmToHost, Direction::Bidirectional] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let guest = root.path().join("guest");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&guest).unwrap();
        std::fs::write(guest.join("file"), b"content").unwrap();
        let file = std::fs::File::open(guest.join("file")).unwrap();
        assert_eq!(
            unsafe {
                libc::fsetxattr(
                    file.as_raw_fd(),
                    c"user.note".as_ptr(),
                    b"keep".as_ptr().cast(),
                    4,
                    0,
                )
            },
            0
        );
        let inode = file.metadata().unwrap().ino();
        let path = RelativePath::new(b"file").unwrap();
        let mut host =
            FilesystemEndpoint::open(&source, Limits::default(), Permissions::default()).unwrap();
        let mut vm = FilesystemEndpoint::open(
            &guest,
            Limits::default(),
            Permissions {
                xattrs: vec!["user.note".into()],
                ..Permissions::default()
            },
        )
        .unwrap();
        let state = root.path().join("state");
        let mut coordinator =
            Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, direction)
            .unwrap();
        assert!(host.scan().unwrap()[&path].xattrs.is_empty());
        assert_eq!(vm.scan().unwrap()[&path].xattrs["user.note"], b"keep");

        for name in ["new", "after-reopen"] {
            std::fs::write(guest.join(name), b"output").unwrap();
            coordinator
                .synchronize("vm", &mut host, &mut vm, direction)
                .unwrap();
            assert_eq!(std::fs::read(source.join(name)).unwrap(), b"output");
            assert_eq!(vm.scan().unwrap()[&path].xattrs["user.note"], b"keep");
            assert_eq!(std::fs::metadata(guest.join("file")).unwrap().ino(), inode);
            drop(coordinator);
            coordinator =
                Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Mapping {
    Mode,
    Xattrs,
}

#[test]
fn host_to_vm_hardlink_extension_preserves_mapped_modes() {
    hardlink_extension(Direction::HostToVm, Mapping::Mode);
}

#[test]
fn bidirectional_hardlink_extension_preserves_mapped_modes() {
    hardlink_extension(Direction::Bidirectional, Mapping::Mode);
}

#[test]
fn host_to_vm_hardlink_extension_preserves_mapped_xattrs() {
    hardlink_extension(Direction::HostToVm, Mapping::Xattrs);
}

#[test]
fn bidirectional_hardlink_extension_preserves_mapped_xattrs() {
    hardlink_extension(Direction::Bidirectional, Mapping::Xattrs);
}

fn hardlink_extension(direction: Direction, mapping: Mapping) {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("a"), b"content").unwrap();
    std::fs::set_permissions(source.join("a"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut source_permissions = Permissions::default();
    let mut guest_permissions = Permissions::default();
    match mapping {
        Mapping::Mode => guest_permissions.file_mode = 0o600,
        Mapping::Xattrs => {
            source_permissions.xattrs = vec!["user.note".into(), "user.source-only".into()];
            guest_permissions.xattrs = vec!["user.note".into()];
            let file = std::fs::File::open(source.join("a")).unwrap();
            for (name, value) in [(c"user.note", b"keep"), (c"user.source-only", b"drop")] {
                assert_eq!(
                    unsafe {
                        libc::fsetxattr(
                            file.as_raw_fd(),
                            name.as_ptr(),
                            value.as_ptr().cast(),
                            value.len(),
                            0,
                        )
                    },
                    0
                );
            }
        }
    }
    let guest_mode = guest_permissions.file_mode;
    let mut host =
        FilesystemEndpoint::open(&source, Limits::default(), source_permissions).unwrap();
    let mut vm = FilesystemEndpoint::open(&guest, Limits::default(), guest_permissions).unwrap();
    let state = root.path().join("state");
    let open = || Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut coordinator = open();
    coordinator
        .synchronize("vm", &mut host, &mut vm, direction)
        .unwrap();
    let a = RelativePath::new(b"a").unwrap();
    let accepted_guest = vm.scan().unwrap()[&a].clone();
    assert_eq!(accepted_guest.mode, guest_mode);
    assert!(!accepted_guest.xattrs.contains_key("user.source-only"));
    if matches!(mapping, Mapping::Xattrs) {
        assert_eq!(accepted_guest.xattrs["user.note"], b"keep");
    }

    // Extend once in the current session and again after reopening the accepted baseline.
    for name in ["b", "c"] {
        std::fs::hard_link(source.join("a"), source.join(name)).unwrap();
        let revision = coordinator
            .synchronize("vm", &mut host, &mut vm, direction)
            .unwrap_or_else(|error| panic!("{direction:?} {mapping:?}, adding {name}: {error}"));
        let source_manifest = host.scan().unwrap();
        let guest_manifest = vm.scan().unwrap();
        assert_eq!(source_manifest.len(), guest_manifest.len());
        let inode = std::fs::metadata(guest.join("a")).unwrap().ino();
        for (path, entry) in &guest_manifest {
            assert_eq!(entry.kind, accepted_guest.kind);
            assert_eq!(entry.mode, accepted_guest.mode);
            assert_eq!(entry.xattrs, accepted_guest.xattrs);
            assert_eq!(entry.hardlink, (path != &a).then(|| a.clone()));
            assert_eq!(source_manifest[path].mode, 0o644);
            let file =
                std::fs::File::open(guest.join(std::ffi::OsStr::from_bytes(path.as_bytes())))
                    .unwrap();
            assert_eq!(file.metadata().unwrap().ino(), inode);
            assert_eq!(file.metadata().unwrap().mode() & 0o777, guest_mode);
            if matches!(mapping, Mapping::Xattrs) {
                assert_eq!(source_manifest[path].xattrs["user.source-only"], b"drop");
                assert_eq!(
                    unsafe {
                        libc::fgetxattr(
                            file.as_raw_fd(),
                            c"user.source-only".as_ptr(),
                            std::ptr::null_mut(),
                            0,
                        )
                    },
                    -1
                );
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENODATA)
                );
            }
        }
        drop(coordinator);
        coordinator = open();
        assert_eq!(
            coordinator
                .synchronize("vm", &mut host, &mut vm, direction)
                .unwrap(),
            revision
        );
        assert_eq!(vm.scan().unwrap(), guest_manifest);
        assert_eq!(std::fs::metadata(guest.join("a")).unwrap().ino(), inode);
    }
}
