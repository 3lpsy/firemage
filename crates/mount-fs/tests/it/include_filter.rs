use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, EntryKind, Limits, Permissions, RelativePath,
};
use std::{collections::BTreeMap, path::Path};

fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes().to_vec()).unwrap()
}
fn endpoint(root: &Path, include: &[&str], ignore: &[&str], limits: Limits) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, limits, Permissions::default())
        .unwrap()
        .with_filters(
            &include
                .iter()
                .map(|value| (*value).into())
                .collect::<Vec<_>>(),
            &ignore
                .iter()
                .map(|value| (*value).into())
                .collect::<Vec<_>>(),
        )
        .unwrap()
}

#[test]
fn include_selection_skips_large_unselected_files_before_hashing_and_quotas() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("src/main.rs"), b"ok").unwrap();
    std::fs::File::create(root.path().join("src/huge.bin"))
        .unwrap()
        .set_len(1024 * 1024 * 1024)
        .unwrap();
    let mut selected = endpoint(
        root.path(),
        &["src/*.rs"],
        &[],
        Limits {
            max_file_bytes: 4,
            max_total_bytes: 16,
            ..Limits::default()
        },
    );
    let manifest = selected.scan().unwrap();
    assert_eq!(manifest.len(), 2);
    assert!(manifest.contains_key(&path("src")));
    assert!(manifest.contains_key(&path("src/main.rs")));
    assert!(selected.retained_directories().contains(&path("src")));
}

#[test]
fn restrictive_includes_skip_unrelated_directory_traversal() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("src/main.rs"), b"ok").unwrap();
    std::fs::create_dir(root.path().join("unrelated")).unwrap();
    for index in 0..1100 {
        std::fs::write(root.path().join(format!("unrelated/{index}")), b"hidden").unwrap();
    }
    let limits = Limits {
        max_entries: 3,
        ..Limits::default()
    };
    let mut selected = endpoint(root.path(), &["src/**"], &[], limits.clone());
    let manifest = selected.scan().unwrap();
    assert_eq!(manifest.len(), 2);
    assert!(manifest.contains_key(&path("src/main.rs")));
    let mut empty = endpoint(root.path(), &[], &[], limits);
    assert!(empty.scan().unwrap().is_empty());
}

#[test]
fn excluded_files_and_partial_hardlink_groups_remain_untouched() {
    for selected_name in ["a", "z"] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a"), b"private").unwrap();
        std::fs::hard_link(root.path().join("a"), root.path().join("z")).unwrap();
        let mut selected = endpoint(root.path(), &[selected_name], &[], Limits::default());
        assert!(selected.scan().unwrap().is_empty());
        assert_eq!(selected.skipped(), [path("a"), path("z")]);
        assert_eq!(std::fs::read(root.path().join("a")).unwrap(), b"private");
        assert_eq!(std::fs::read(root.path().join("z")).unwrap(), b"private");
    }
}

#[test]
fn removing_selected_descendant_preserves_parent_and_hidden_files() {
    let state = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    for root in [source.path(), guest.path()] {
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/private.txt"), b"private").unwrap();
    }
    std::fs::write(source.path().join("src/main.rs"), b"code").unwrap();
    let mut a = endpoint(source.path(), &["src/*.rs"], &[], Limits::default());
    let mut b = endpoint(guest.path(), &["src/*.rs"], &[], Limits::default());
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("vm", &mut a, &mut b, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        std::fs::read(guest.path().join("src/main.rs")).unwrap(),
        b"code"
    );
    std::fs::remove_file(source.path().join("src/main.rs")).unwrap();
    coordinator
        .synchronize("vm", &mut a, &mut b, Direction::Bidirectional)
        .unwrap();
    assert!(!guest.path().join("src/main.rs").exists());
    for root in [source.path(), guest.path()] {
        assert_eq!(
            std::fs::read(root.join("src/private.txt")).unwrap(),
            b"private"
        );
    }
}

#[test]
fn filesystem_boundary_rejects_hidden_file_operations_and_excluded_parent_creation() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("src/private.txt"), b"private").unwrap();
    let mut complete = endpoint(root.path(), &["**"], &[], Limits::default());
    let expected = complete.scan().unwrap()[&path("src/private.txt")].clone();
    let mut selected = endpoint(
        root.path(),
        &["src/*.rs"],
        &["src/generated"],
        Limits::default(),
    );
    selected.scan().unwrap();
    assert!(
        selected
            .read(&path("src/private.txt"), &expected, &mut Vec::new())
            .is_err()
    );
    assert!(
        selected
            .remove(&path("src/private.txt"), &expected)
            .is_err()
    );
    assert!(
        selected
            .apply(
                &path("src/other.txt"),
                None,
                &expected,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    let directory = Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        xattrs: BTreeMap::new(),
        hardlink: None,
        modified_ns: None,
    };
    assert!(
        selected
            .apply(
                &path("src/generated"),
                None,
                &directory,
                &mut std::io::empty()
            )
            .is_err()
    );
    assert_eq!(
        std::fs::read(root.path().join("src/private.txt")).unwrap(),
        b"private"
    );
}
