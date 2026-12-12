#![allow(unsafe_code)]
use super::*;
use std::os::unix::fs::MetadataExt;

fn abandon(stage: Staging) {
    let parent = stage.parent.as_raw_fd();
    let directory = stage.directory.as_raw_fd();
    std::mem::forget(stage);
    unsafe {
        libc::close(parent);
        libc::close(directory);
    }
}

#[test]
fn replaced_directory_during_creation_is_neither_marked_nor_removed() {
    for open_fails in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let parent = std::fs::File::open(root.path()).unwrap();
        let mut replacement = None;
        let error = Staging::create_layout_with_open(
            parent.as_raw_fd(),
            layout::Layout::Batch(2),
            |fd, name, flags| {
                let path = root.path().join(std::str::from_utf8(name).unwrap());
                std::fs::rename(&path, root.path().join("original"))?;
                std::fs::create_dir(&path)?;
                replacement = Some(path);
                if open_fails {
                    Err(io::Error::from_raw_os_error(libc::EMFILE))
                } else {
                    sys::open_beneath(fd, name, flags)
                }
            },
        )
        .err()
        .unwrap()
        .into_io();
        assert_eq!(
            firemage_mount_sync::endpoint_error_kind(&error),
            Some(firemage_mount_sync::EndpointErrorKind::Changed)
        );
        let replacement = replacement.unwrap();
        assert!(root.path().join("original").is_dir());
        assert!(replacement.is_dir());
        let fd = std::fs::File::open(&replacement).unwrap();
        assert_eq!(
            unsafe {
                libc::fgetxattr(
                    fd.as_raw_fd(),
                    MARKER.as_ptr().cast(),
                    std::ptr::null_mut(),
                    0,
                )
            },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ENODATA)
        );
    }
}

#[test]
fn renamed_census_directory_cannot_double_count_an_outside_link() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let parent = std::fs::File::open(&root).unwrap();
    let stage = Staging::reserve_batch(parent.as_raw_fd(), 1)
        .unwrap()
        .unwrap();
    let original = root.join(stage.name.to_str().unwrap());
    let later = root.join("zzz-census");
    std::fs::create_dir(&later).unwrap();
    let outside = outer.path().join("outside");
    std::fs::write(&outside, b"outside").unwrap();
    std::fs::hard_link(&outside, original.join("slot-00")).unwrap();
    let before = std::fs::metadata(&outside).unwrap();
    let mut renamed = false;
    let mut restored = false;
    let mut directories = Vec::new();
    let result = crate::staging::reclaim::reclaim_with_visit(
        parent.as_raw_fd(),
        parent.as_raw_fd(),
        stage.name.as_bytes(),
        10,
        &mut || Ok(()),
        &mut |directory, child| {
            if child.is_none() {
                directories.push(directory.to_vec());
            }
            // Queue the same inode under two names, restoring the first before its visit.
            if directory.is_empty() && child == Some(b"zzz-census".as_slice()) {
                std::fs::rename(&original, &later)?;
                renamed = true;
            }
            if directory == stage.name.as_bytes() && child.is_none() {
                assert!(renamed);
                std::fs::rename(&later, &original)?;
                restored = true;
            }
            Ok(())
        },
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        "staging census directory was visited twice"
    );
    assert!(renamed && restored);
    assert_eq!(
        directories,
        [
            Vec::new(),
            b"zzz-census".to_vec(),
            stage.name.as_bytes().to_vec()
        ]
    );
    assert!(original.join("slot-00").exists());
    let after = std::fs::metadata(&outside).unwrap();
    assert_eq!((before.ino(), before.nlink()), (after.ino(), after.nlink()));
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
    abandon(stage);
}

#[test]
fn multi_slot_reopen_preserves_installed_files_and_removes_only_scratch() {
    for state in ["empty", "partial", "prepared", "alias"] {
        let root = tempfile::tempdir().unwrap();
        let parent = std::fs::File::open(root.path()).unwrap();
        let stage = Staging::reserve_batch(parent.as_raw_fd(), 2)
            .unwrap()
            .unwrap();
        let directory = root.path().join(stage.name.to_str().unwrap());
        let installed = root.path().join("installed");
        std::fs::write(directory.join("slot-00"), b"durable").unwrap();
        std::fs::File::open(directory.join("slot-00"))
            .unwrap()
            .sync_all()
            .unwrap();
        stage
            .publish_slot(
                &stage.slot(0).unwrap(),
                &CString::new("installed").unwrap(),
                libc::RENAME_NOREPLACE,
            )
            .unwrap();
        sys::sync(parent.as_raw_fd()).unwrap();
        let before = std::fs::metadata(&installed).unwrap();
        match state {
            "partial" => std::fs::write(directory.join("slot-01"), b"part").unwrap(),
            "prepared" => {
                std::fs::write(directory.join("slot-01"), b"prepared").unwrap();
                std::fs::File::open(directory.join("slot-01"))
                    .unwrap()
                    .sync_all()
                    .unwrap();
            }
            "alias" => std::fs::hard_link(&installed, directory.join("slot-00")).unwrap(),
            _ => (),
        }
        abandon(stage);
        let mut endpoint =
            FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default())
                .unwrap();
        assert_eq!(endpoint.scan().unwrap().len(), 1);
        assert!(!directory.exists());
        let after = std::fs::metadata(&installed).unwrap();
        assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
        assert_eq!(after.nlink(), 1);
        assert_eq!(std::fs::read(&installed).unwrap(), b"durable");
    }
}

#[test]
fn all_slot_validation_precedes_any_reclamation_deletion() {
    for fault in [
        "marker",
        "count",
        "name",
        "directory",
        "symlink",
        "fifo",
        "duplicate",
        "outside",
    ] {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let parent = std::fs::File::open(&root).unwrap();
        let stage = Staging::reserve_batch(parent.as_raw_fd(), 2)
            .unwrap()
            .unwrap();
        let directory = root.join(stage.name.to_str().unwrap());
        let first = directory.join("slot-00");
        let second = directory.join("slot-01");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let outside = outer.path().join("outside");
        std::fs::write(&outside, b"outside").unwrap();
        match fault {
            "marker" | "count" => {
                let marker = if fault == "marker" {
                    b"v3:2:wrong".to_vec()
                } else {
                    format!("v2:33:{}", stage.name.to_str().unwrap()).into_bytes()
                };
                assert_eq!(
                    unsafe {
                        libc::fsetxattr(
                            stage.directory.as_raw_fd(),
                            MARKER.as_ptr().cast(),
                            marker.as_ptr().cast(),
                            marker.len(),
                            0,
                        )
                    },
                    0
                );
            }
            "name" => {
                std::fs::rename(&second, directory.join("slot-99")).unwrap();
            }
            _ => {
                std::fs::remove_file(&second).unwrap();
                match fault {
                    "directory" => std::fs::create_dir(&second).unwrap(),
                    "symlink" => std::os::unix::fs::symlink("missing", &second).unwrap(),
                    "fifo" => assert_eq!(
                        unsafe {
                            libc::mkfifo(
                                sys::cstring(second.as_os_str().as_encoded_bytes())
                                    .unwrap()
                                    .as_ptr(),
                                0o600,
                            )
                        },
                        0
                    ),
                    "duplicate" => std::fs::hard_link(&first, &second).unwrap(),
                    "outside" => std::fs::hard_link(&outside, &second).unwrap(),
                    _ => unreachable!(),
                }
            }
        }
        assert!(!matches!(
            reclaim(
                parent.as_raw_fd(),
                parent.as_raw_fd(),
                stage.name.as_bytes(),
                100
            ),
            Ok(true)
        ));
        assert_eq!(std::fs::read(&first).unwrap(), b"first", "{fault}");
        assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
        assert!(directory.exists());
        abandon(stage);
    }
}

#[test]
fn many_internal_aliases_use_one_bounded_census_and_honor_cancellation() {
    let root = tempfile::tempdir().unwrap();
    let parent = std::fs::File::open(root.path()).unwrap();
    let stage = Staging::reserve_batch(parent.as_raw_fd(), 2)
        .unwrap()
        .unwrap();
    let directory = root.path().join(stage.name.to_str().unwrap());
    let mut targets = std::collections::BTreeMap::new();
    for index in 0..2 {
        let slot = directory.join(format!("slot-{index:02}"));
        std::fs::write(&slot, [index as u8]).unwrap();
        std::fs::hard_link(&slot, root.path().join(format!("target-{index}"))).unwrap();
        let stat = sys::stat_at(
            stage.directory.as_raw_fd(),
            stage.slot(index).unwrap().as_bytes(),
        )
        .unwrap();
        targets.insert((stat.st_dev, stat.st_ino), stat);
    }
    let mut directories = Vec::new();
    let mut entries = Vec::new();
    crate::staging::links::ensure_internal(
        parent.as_raw_fd(),
        &targets,
        5,
        &mut || Ok(()),
        &mut |directory, child| {
            if let Some(child) = child {
                entries.push((directory.to_vec(), child.to_vec()));
            } else {
                directories.push(directory.to_vec());
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(directories, [Vec::new(), stage.name.as_bytes().to_vec()]);
    assert_eq!(entries.len(), 5);
    assert_eq!(
        entries
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        5
    );
    assert!(
        crate::staging::reclaim_with_checkpoint(
            parent.as_raw_fd(),
            parent.as_raw_fd(),
            stage.name.as_bytes(),
            5,
            &mut || Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
        )
        .is_err()
    );
    assert!(directory.join("slot-00").exists());
    assert!(directory.join("slot-01").exists());
    assert!(
        reclaim(
            parent.as_raw_fd(),
            parent.as_raw_fd(),
            stage.name.as_bytes(),
            5
        )
        .unwrap()
    );
    for index in 0..2 {
        assert_eq!(
            std::fs::metadata(root.path().join(format!("target-{index}")))
                .unwrap()
                .nlink(),
            1
        );
    }
}
