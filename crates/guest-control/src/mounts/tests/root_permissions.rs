use super::super::{
    Registry,
    root_permissions::{Metadata, Operations, System},
};
use firemage_guest_control_protocol::Binding as Definition;
use firemage_mount_types::{
    AttachmentDefinition, Direction, GuestAttachmentConfig, Limits, Permissions,
};
use std::{
    fs::File,
    io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
    sync::{Arc, atomic::Ordering},
};

fn definition(root: &Path, id: &str, generation: u64, mode: u32) -> Definition {
    Definition {
        generation,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: AttachmentDefinition {
                mount_id: id.into(),
                guest_path: root.join(id).to_str().unwrap().into(),
                direction: Direction::Bidirectional,
                read_only: false,
                startup: Default::default(),
                permissions: Permissions {
                    directory_mode: mode,
                    ..Default::default()
                },
            },
            limits: Limits::default(),
            ignore: vec![],
        },
    }
}

#[test]
fn roots_receive_modes_and_unspecified_owners_preserve_existing_metadata() {
    let parent = tempfile::tempdir().unwrap();
    let before = parent.path().metadata().unwrap();
    std::fs::create_dir(parent.path().join("existing")).unwrap();
    let existing = parent.path().join("existing").metadata().unwrap();
    let registry = Registry::new().unwrap();
    registry
        .replace(vec![
            definition(parent.path(), "existing", 1, 0o770),
            definition(parent.path(), "new", 1, 0o750),
        ])
        .unwrap();
    for (id, mode) in [("existing", 0o770), ("new", 0o750)] {
        let metadata = registry.get(id).unwrap().directory.metadata().unwrap();
        assert_eq!(metadata.mode() & 0o7777, mode);
        assert_eq!(
            (metadata.uid(), metadata.gid()),
            (existing.uid(), existing.gid())
        );
    }
    let after = parent.path().metadata().unwrap();
    assert_eq!(
        (before.uid(), before.gid(), before.mode()),
        (after.uid(), after.gid(), after.mode())
    );
}

#[test]
fn root_owner_fields_are_independent_and_timestamps_and_identity_survive() {
    let root = tempfile::tempdir().unwrap();
    let directory = File::open(root.path()).unwrap();
    let endpoint = firemage_mount_fs::FilesystemEndpoint::from_directory(
        directory.try_clone().unwrap().into(),
        Limits::default(),
        Permissions::default(),
    )
    .unwrap()
    .with_root_identity()
    .unwrap();
    use firemage_mount_sync::Endpoint;
    let identity = endpoint.tree_identity().unwrap().to_owned();
    let before = directory.metadata().unwrap();
    for permissions in [
        Permissions {
            uid: Some(before.uid()),
            directory_mode: 0o751,
            ..Default::default()
        },
        Permissions {
            gid: Some(before.gid()),
            directory_mode: 0o750,
            ..Default::default()
        },
    ] {
        System.apply(&directory, &permissions).unwrap();
        let after = directory.metadata().unwrap();
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_eq!(
            (
                after.atime(),
                after.atime_nsec(),
                after.mtime(),
                after.mtime_nsec()
            ),
            (
                before.atime(),
                before.atime_nsec(),
                before.mtime(),
                before.mtime_nsec()
            )
        );
        assert_eq!(endpoint.tree_identity().unwrap(), identity);
    }
}

#[test]
fn root_permissions_follow_the_pinned_inode_after_an_ancestor_is_replaced() {
    let parent = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = firemage_guest_workload::directory(
        parent.path().join("old/mount").to_str().unwrap(),
        false,
    )
    .unwrap();
    let outside_before = outside.path().metadata().unwrap().mode();
    std::fs::rename(parent.path().join("old"), parent.path().join("retained")).unwrap();
    symlink(outside.path(), parent.path().join("old")).unwrap();
    System
        .apply(
            &root,
            &Permissions {
                directory_mode: 0o711,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        parent
            .path()
            .join("retained/mount")
            .metadata()
            .unwrap()
            .mode()
            & 0o7777,
        0o711
    );
    assert_eq!(outside.path().metadata().unwrap().mode(), outside_before);
    assert!(!outside.path().join("mount").exists());
}

#[test]
fn rejected_mixed_updates_preserve_roots_and_live_bindings() {
    let root = tempfile::tempdir().unwrap();
    let registry = Registry::new().unwrap();
    let one = definition(root.path(), "one", 1, 0o750);
    let two = definition(root.path(), "two", 1, 0o751);
    registry.replace(vec![one.clone(), two.clone()]).unwrap();
    let old_one = registry.get("one").unwrap();
    let old_two = registry.get("two").unwrap();
    for mut bad in [two.clone(), definition(root.path(), "three", 2, 0o777)] {
        if bad.config.attachment.mount_id == "two" {
            bad.config.attachment.permissions.directory_mode = 0o777;
        } else {
            symlink(root.path().join("two"), root.path().join("three")).unwrap();
        }
        assert!(
            registry
                .replace(vec![definition(root.path(), "one", 2, 0o777), bad])
                .is_err()
        );
        assert_eq!(old_one.directory.metadata().unwrap().mode() & 0o7777, 0o750);
        assert!(Arc::ptr_eq(&old_one, &registry.get("one").unwrap()));
        assert!(Arc::ptr_eq(&old_two, &registry.get("two").unwrap()));
        assert!(old_one.active.load(Ordering::Acquire));
    }
    let mut bad = definition(root.path(), "three", 2, 0o777);
    bad.config.attachment.guest_path = root.path().join("four").to_str().unwrap().into();
    bad.config.ignore = vec!["/".into()];
    assert!(
        registry
            .replace(vec![definition(root.path(), "one", 2, 0o777), bad])
            .is_err()
    );
    assert_eq!(old_one.directory.metadata().unwrap().mode() & 0o7777, 0o750);
}

struct Failures {
    commits: usize,
    rollback: bool,
}
impl Operations for Failures {
    fn apply(&mut self, directory: &File, permissions: &Permissions) -> io::Result<()> {
        self.commits += 1;
        System.apply(directory, permissions)?;
        if self.commits == 2 {
            Err(io::Error::other("injected metadata commit failure"))
        } else {
            Ok(())
        }
    }
    fn restore(&mut self, directory: &File, metadata: Metadata) -> io::Result<()> {
        if self.rollback && directory.metadata()?.mode() & 0o777 == 0o770 {
            Err(io::Error::other("injected root rollback failure"))
        } else {
            System.restore(directory, metadata)
        }
    }
}

#[test]
fn a_later_commit_failure_restores_every_touched_root_including_the_failing_root() {
    let root = tempfile::tempdir().unwrap();
    let registry = Registry::new().unwrap();
    registry
        .replace(vec![
            definition(root.path(), "one", 1, 0o750),
            definition(root.path(), "two", 1, 0o751),
        ])
        .unwrap();
    let old = registry.get("one").unwrap();
    let error = registry
        .replace_using(
            vec![
                definition(root.path(), "one", 2, 0o770),
                definition(root.path(), "two", 2, 0o771),
            ],
            &mut Failures {
                commits: 0,
                rollback: false,
            },
        )
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("injected metadata commit failure")
    );
    assert_eq!(old.directory.metadata().unwrap().mode() & 0o7777, 0o750);
    assert_eq!(
        registry
            .get("two")
            .unwrap()
            .directory
            .metadata()
            .unwrap()
            .mode()
            & 0o7777,
        0o751
    );
    assert!(Arc::ptr_eq(&old, &registry.get("one").unwrap()));
    assert!(registry.missing().is_empty());
}

#[test]
fn a_poisoned_old_gate_is_discovered_before_any_root_permissions_change() {
    let root = tempfile::tempdir().unwrap();
    let registry = Registry::new().unwrap();
    registry
        .replace(vec![
            definition(root.path(), "one", 1, 0o750),
            definition(root.path(), "two", 1, 0o751),
        ])
        .unwrap();
    let one = registry.get("one").unwrap();
    let two = registry.get("two").unwrap();
    assert!(
        std::thread::spawn(move || {
            let _gate = two.gate.lock().unwrap();
            panic!("poison the old binding gate");
        })
        .join()
        .is_err()
    );
    assert!(
        registry
            .replace(vec![
                definition(root.path(), "one", 2, 0o770),
                definition(root.path(), "two", 2, 0o771)
            ])
            .is_err()
    );
    assert_eq!(one.directory.metadata().unwrap().mode() & 0o7777, 0o750);
    assert!(one.active.load(Ordering::Acquire));
    assert!(Arc::ptr_eq(&one, &registry.get("one").unwrap()));
}

#[test]
fn failed_rollback_fences_only_the_affected_root_and_original_generation_can_repair_it() {
    let root = tempfile::tempdir().unwrap();
    let registry = Registry::new().unwrap();
    let original = definition(root.path(), "one", 1, 0o750);
    let two = definition(root.path(), "two", 1, 0o751);
    let healthy = definition(root.path(), "healthy", 1, 0o752);
    registry
        .replace(vec![original.clone(), two.clone(), healthy.clone()])
        .unwrap();
    let old = registry.get("one").unwrap();
    let other = registry.get("healthy").unwrap();
    old.epoch.store(7, Ordering::Release);
    let mut endpoint = super::super::endpoint::Fenced {
        run: None,
        binding: old.clone(),
        epoch: 7,
        endpoint: old.endpoint().unwrap(),
    };
    assert!(
        registry
            .replace_using(
                vec![
                    definition(root.path(), "one", 2, 0o770),
                    definition(root.path(), "two", 2, 0o771),
                    healthy.clone()
                ],
                &mut Failures {
                    commits: 0,
                    rollback: true
                }
            )
            .is_err()
    );
    use firemage_mount_sync::Endpoint;
    assert!(endpoint.scan().is_err());
    assert!(registry.get("one").is_err());
    assert_eq!(registry.definitions().len(), 2);
    assert!(registry.missing()[0].contains("one root permission rollback failed"));
    assert!(Arc::ptr_eq(&other, &registry.get("healthy").unwrap()));
    std::fs::rename(root.path().join("one"), root.path().join("retained")).unwrap();
    std::fs::create_dir(root.path().join("one")).unwrap();
    std::fs::set_permissions(
        root.path().join("one"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    registry.replace(vec![original, two, healthy]).unwrap();
    let repaired = registry.get("one").unwrap();
    assert!(!Arc::ptr_eq(&old, &repaired));
    assert!(!old.active.load(Ordering::Acquire));
    assert!(registry.missing().is_empty());
    assert_eq!(
        repaired.directory.metadata().unwrap().mode() & 0o7777,
        0o750
    );
    assert_eq!(
        root.path().join("one").metadata().unwrap().mode() & 0o7777,
        0o700
    );
}
