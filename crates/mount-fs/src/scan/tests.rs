use crate::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, EntryKind, Limits, Permissions, RelativePath};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, os::fd::AsRawFd, os::unix::fs::MetadataExt};

fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}

fn entry(leader: Option<&str>) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 6,
            digest: Sha256::digest(b"shared").into(),
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: leader.map(path),
        modified_ns: None,
    }
}

fn install(endpoint: &mut FilesystemEndpoint, name: &str, leader: Option<&str>) {
    endpoint
        .apply(&path(name), None, &entry(leader), &mut &b"shared"[..])
        .unwrap();
}

fn endpoint(root: &std::path::Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, Limits::default(), Permissions::default()).unwrap()
}

#[test]
fn ordinary_scans_and_installations_do_not_allocate_member_sets() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..128 {
        std::fs::write(root.path().join(format!("file-{index}")), b"shared").unwrap();
    }
    let mut endpoint = endpoint(root.path());
    assert_eq!(endpoint.scan().unwrap().len(), 128);
    assert!(endpoint.members.is_empty());
    assert!(endpoint.hardlinks.is_empty());
    install(&mut endpoint, "new", None);
    assert!(endpoint.fresh.contains_key(&path("new")));
    assert!(endpoint.members.is_empty());
    assert!(endpoint.hardlinks.is_empty());
}

#[test]
fn lazy_group_creation_survives_rescans_and_leader_removal() {
    let root = tempfile::tempdir().unwrap();
    let mut endpoint = endpoint(root.path());
    install(&mut endpoint, "a", None);
    install(&mut endpoint, "b", Some("a"));
    install(&mut endpoint, "c", Some("a"));
    let metadata = std::fs::metadata(root.path().join("a")).unwrap();
    let key = (metadata.dev(), metadata.ino());
    assert_eq!(
        endpoint.members[&key],
        BTreeSet::from([path("a"), path("b"), path("c")])
    );
    assert_eq!(endpoint.hardlinks[&key], 3);
    let scanned = endpoint.scan().unwrap();
    assert_eq!(endpoint.members[&key].len(), 3);
    endpoint.remove(&path("a"), &scanned[&path("a")]).unwrap();
    assert_eq!(endpoint.entry(&path("b")).unwrap().hardlink, None);
    assert_eq!(
        endpoint.entry(&path("c")).unwrap().hardlink,
        Some(path("b"))
    );
    install(&mut endpoint, "a", None);
    let scanned = endpoint.scan().unwrap();
    assert_eq!(scanned[&path("a")].hardlink, None);
    assert_eq!(
        endpoint.members[&key],
        BTreeSet::from([path("b"), path("c")])
    );
    endpoint.remove(&path("c"), &scanned[&path("c")]).unwrap();
    assert_eq!(endpoint.entry(&path("b")).unwrap().hardlink, None);
    endpoint.scan().unwrap();
    assert!(endpoint.members.is_empty());
}

#[test]
fn installing_an_inode_clears_old_proof_and_external_links_still_block_mutation() {
    let root = tempfile::tempdir().unwrap();
    let mount = root.path().join("mount");
    std::fs::create_dir(&mount).unwrap();
    let mut endpoint = endpoint(&mount);
    install(&mut endpoint, "a", None);
    let metadata = std::fs::metadata(mount.join("a")).unwrap();
    let key = (metadata.dev(), metadata.ino());
    endpoint.hardlinks.insert(key, 2);
    endpoint
        .members
        .insert(key, BTreeSet::from([path("stale"), path("other")]));
    endpoint.leaders.insert(key, path("stale"));
    endpoint
        .record_file_install(&path("a"), endpoint.root.as_raw_fd(), b"a")
        .unwrap();
    assert!(endpoint.hardlinks.is_empty());
    assert!(endpoint.members.is_empty());
    assert!(endpoint.leaders.is_empty());
    std::fs::hard_link(mount.join("a"), root.path().join("outside")).unwrap();
    assert!(
        endpoint
            .apply(&path("b"), None, &entry(Some("a")), &mut &b"shared"[..])
            .is_err()
    );
    assert!(!mount.join("b").exists());
    assert_eq!(
        std::fs::metadata(root.path().join("outside"))
            .unwrap()
            .nlink(),
        2
    );
}
