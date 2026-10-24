use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{
    Coordinator, Endpoint, EndpointErrorKind, FilteredEndpoint, OperationContext,
    endpoint_error_kind,
};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, EntryKind, Limits, Permissions, RelativePath, ScanIssueCode,
};
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};

const ZIP: &str = "ios/build/device-testing.zip";
const RULES: &[&str] = &["ios/build", "!ios/build/device-testing.zip"];

fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}
fn patterns(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}
fn endpoint(root: &Path, ignore: &[&str], limits: &Limits) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, limits.clone(), Permissions::default())
        .unwrap()
        .with_filters(&["**".into()], &patterns(ignore))
        .unwrap()
}

#[test]
fn exact_exception_prunes_large_sibling_tree_and_hidden_payload_before_limits_and_hashing() {
    let root = tempfile::tempdir().unwrap();
    let hidden_tree = root.path().join("ios/build/device-testing.zip-other");
    fs::create_dir_all(&hidden_tree).unwrap();
    fs::write(root.path().join(ZIP), b"zip").unwrap();
    fs::write(root.path().join("healthy"), b"ok").unwrap();
    let limits = Limits {
        max_entries: 4,
        max_file_bytes: 8,
        max_total_bytes: 16,
        ..Limits::default()
    };
    let listing_bound = limits.max_entries * 4 + 1024;
    for index in 0..=listing_bound {
        fs::File::create(hidden_tree.join(index.to_string())).unwrap();
    }
    let huge = root.path().join("ios/build/oversized.bin");
    fs::File::create(&huge).unwrap().set_len(1 << 40).unwrap();
    let context = OperationContext::new(&limits, None).unwrap();
    let mut source = endpoint(root.path(), RULES, &limits);
    source.set_operation_context(Some(context.clone()));
    let manifest = source.scan().unwrap();
    assert_eq!(manifest.len(), 4);
    assert!(manifest.contains_key(&path(ZIP)));
    assert!(manifest.contains_key(&path("healthy")));
    assert!(source.retained_directories().contains(&path("ios/build")));
    assert!(source.scan_issues().is_empty());
    assert!(source.skipped().is_empty());
    assert_eq!(context.activity().unwrap().bytes_hashed, 5);
    assert_eq!(fs::metadata(huge).unwrap().len(), 1 << 40);
    let mut reexcluded = endpoint(
        root.path(),
        &[
            "ios/build",
            "!ios/build/device-testing.zip",
            "ios/build/device-testing.zip",
        ],
        &limits,
    );
    assert!(!reexcluded.scan().unwrap().contains_key(&path(ZIP)));
}

#[test]
fn zip_changes_and_deletions_converge_in_both_directions_while_hidden_children_survive() {
    for origin_is_guest in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let guest = temp.path().join("guest");
        for root in [&source, &guest] {
            fs::create_dir_all(root.join("ios/build")).unwrap();
        }
        let (origin, destination) = if origin_is_guest {
            (&guest, &source)
        } else {
            (&source, &guest)
        };
        fs::write(origin.join(ZIP), b"first").unwrap();
        let hidden = destination.join("ios/build/private.bin");
        fs::write(&hidden, b"private").unwrap();
        let limits = Limits::default();
        let mut host =
            FilteredEndpoint::new(endpoint(&source, RULES, &limits), &patterns(RULES)).unwrap();
        let mut vm =
            FilteredEndpoint::new(endpoint(&guest, RULES, &limits), &patterns(RULES)).unwrap();
        let state = temp.path().join("state");
        let mut coordinator =
            Coordinator::open(&state, limits.clone(), ConflictPolicy::HostWins).unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert_eq!(fs::read(destination.join(ZIP)).unwrap(), b"first");
        fs::write(destination.join(ZIP), b"reverse edit").unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert_eq!(fs::read(origin.join(ZIP)).unwrap(), b"reverse edit");
        drop(coordinator);
        let mut coordinator = Coordinator::open(&state, limits, ConflictPolicy::HostWins).unwrap();
        fs::remove_file(origin.join(ZIP)).unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert!(!destination.join(ZIP).exists());
        fs::write(origin.join(ZIP), b"again").unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert_eq!(fs::read(destination.join(ZIP)).unwrap(), b"again");
        fs::remove_dir_all(origin.join("ios/build")).unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert!(!destination.join(ZIP).exists());
        assert_eq!(fs::read(&hidden).unwrap(), b"private");
        fs::write(origin.join("healthy"), b"later").unwrap();
        coordinator
            .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
            .unwrap();
        assert_eq!(fs::read(destination.join("healthy")).unwrap(), b"later");
        assert_eq!(fs::read(&hidden).unwrap(), b"private");
        assert!(!origin.join("ios/build/private.bin").exists());
    }
}

#[test]
fn structural_directories_can_be_created_and_removed_without_authorizing_hidden_files() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("ios")).unwrap();
    let limits = Limits::default();
    let mut selected = endpoint(root.path(), RULES, &limits);
    let directory = Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        hardlink: None,
        xattrs: Default::default(),
        modified_ns: None,
    };
    selected
        .apply(&path("ios/build"), None, &directory, &mut std::io::empty())
        .unwrap();
    let hidden = root.path().join("ios/build/private.bin");
    fs::write(&hidden, b"private").unwrap();
    let hidden_entry =
        endpoint(root.path(), &[], &limits).scan().unwrap()[&path("ios/build/private.bin")].clone();
    let mut output = Vec::new();
    assert!(
        selected
            .read(&path("ios/build/private.bin"), &hidden_entry, &mut output)
            .is_err()
    );
    assert!(output.is_empty());
    assert!(
        selected
            .remove(&path("ios/build/private.bin"), &hidden_entry)
            .is_err()
    );
    assert!(
        selected
            .apply(
                &path("ios/build/private.bin"),
                Some(&hidden_entry),
                &hidden_entry,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    assert!(
        selected
            .apply(
                &path("ios/build/other.bin"),
                None,
                &hidden_entry,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    let parent = selected.scan().unwrap()[&path("ios/build")].clone();
    let error = selected.remove(&path("ios/build"), &parent).unwrap_err();
    assert_eq!(
        endpoint_error_kind(&error),
        Some(EndpointErrorKind::DirectoryNotEmpty),
        "{error}"
    );
    assert_eq!(fs::read(&hidden).unwrap(), b"private");
    fs::remove_file(hidden).unwrap();
    selected.remove(&path("ios/build"), &parent).unwrap();
    assert!(!root.path().join("ios/build").exists());
    assert!(
        selected
            .apply(
                &path("ios/build"),
                None,
                &hidden_entry,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    assert!(!root.path().join("ios/build").exists());
}

#[test]
fn an_exception_cannot_split_a_hardlink_group_but_complete_exceptions_preserve_links() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let guest = temp.path().join("guest");
    fs::create_dir_all(source.join("ios/build")).unwrap();
    fs::create_dir(&guest).unwrap();
    fs::write(source.join(ZIP), b"linked zip").unwrap();
    fs::hard_link(source.join(ZIP), source.join("ios/build/alias.zip")).unwrap();
    let limits = Limits::default();
    let mut partial = endpoint(&source, RULES, &limits);
    assert!(!partial.scan().unwrap().contains_key(&path(ZIP)));
    assert!(partial.scan_issues().iter().any(|issue| issue.path == path(ZIP) && issue.code == ScanIssueCode::IncompleteHardlink));
    assert_eq!(fs::metadata(source.join(ZIP)).unwrap().nlink(), 2);
    let all = [
        "ios/build",
        "!ios/build/device-testing.zip",
        "!ios/build/alias.zip",
    ];
    let mut host = endpoint(&source, &all, &limits);
    let mut vm = endpoint(&guest, &all, &limits);
    let mut coordinator =
        Coordinator::open(&temp.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("vm", &mut host, &mut vm, Direction::Bidirectional)
        .unwrap();
    assert_eq!(fs::read(guest.join(ZIP)).unwrap(), b"linked zip");
    assert_eq!(
        fs::metadata(guest.join(ZIP)).unwrap().ino(),
        fs::metadata(guest.join("ios/build/alias.zip"))
            .unwrap()
            .ino()
    );
    assert_eq!(fs::metadata(guest.join(ZIP)).unwrap().nlink(), 2);
}

#[test]
fn structural_ancestor_disappearance_or_replacement_defers_its_previously_scanned_tree() {
    for replace in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir_all(root.join("ios/build")).unwrap();
        fs::write(root.join(ZIP), b"original").unwrap();
        fs::write(root.join("zz-healthy"), b"healthy").unwrap();
        for index in 0..254 {
            fs::File::create(root.join(format!("ios/z{index:03}"))).unwrap();
        }
        let saved = temp.path().join("saved-build");
        let mut selected = endpoint(&root, RULES, &Limits::default());
        let mut changed = false;
        let manifest = selected
            .scan_with_work(false, &mut |work| {
                if !changed && work.entries >= 256 {
                    fs::rename(root.join("ios/build"), &saved)?;
                    if replace {
                        fs::create_dir(root.join("ios/build"))?;
                        fs::write(root.join(ZIP), b"replacement")?;
                    }
                    changed = true;
                }
                Ok(())
            })
            .unwrap();
        assert!(changed);
        assert!(selected.skipped().contains(&path("ios/build")));
        assert!(selected.deferred_paths().contains(&path("ios/build")));
        assert!(
            selected.scan_issues().iter().any(
                |issue| issue.path == path("ios/build") && issue.code == ScanIssueCode::Changed
            )
        );
        assert!(
            !manifest
                .keys()
                .any(|entry| entry == &path("ios/build")
                    || entry.is_descendant_of(&path("ios/build")))
        );
        assert!(manifest.contains_key(&path("zz-healthy")));
        assert_eq!(
            fs::read(saved.join("device-testing.zip")).unwrap(),
            b"original"
        );
    }
}

#[test]
fn wildcard_exceptions_copy_non_utf8_names_and_keep_nonmatching_siblings_private() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let guest = temp.path().join("guest");
    fs::create_dir_all(source.join("ios/build/nested")).unwrap();
    fs::create_dir(&guest).unwrap();
    let raw_zip = std::ffi::OsStr::from_bytes(b"ios/build/nested/device-\xff.zip");
    let raw_hidden = std::ffi::OsStr::from_bytes(b"ios/build/nested/private-\xfe.bin");
    fs::write(source.join(raw_zip), b"non-utf8 zip").unwrap();
    fs::write(source.join(raw_hidden), b"private").unwrap();
    let rules = ["ios/build", "!ios/build/*.zip"];
    let limits = Limits::default();
    let mut host = endpoint(&source, &rules, &limits);
    let mut vm = endpoint(&guest, &rules, &limits);
    let mut coordinator =
        Coordinator::open(&temp.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("vm", &mut host, &mut vm, Direction::HostToVm)
        .unwrap();
    assert_eq!(fs::read(guest.join(raw_zip)).unwrap(), b"non-utf8 zip");
    assert!(!guest.join(raw_hidden).exists());
    assert_eq!(fs::read(source.join(raw_hidden)).unwrap(), b"private");
}
