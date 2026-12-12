use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Limits, Permissions, RelativePath, ScanIssueCode,
};
use std::{
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::Path,
};

fn endpoint(root: &Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, Limits::default(), Permissions::default()).unwrap()
}

fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}

#[test]
fn outside_absolute_chains_and_prefix_aliases_stay_skipped_while_siblings_sync() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("tree");
    let sibling = temp.path().join("tree-other");
    let guest = temp.path().join("guest");
    for directory in [&root, &sibling, &guest] {
        std::fs::create_dir(directory).unwrap();
    }
    std::fs::create_dir(root.join("deep")).unwrap();
    std::fs::write(sibling.join("secret"), b"outside").unwrap();
    std::fs::write(root.join("healthy"), b"healthy").unwrap();
    let alias = temp.path().join("alias");
    symlink(&root, &alias).unwrap();
    symlink(sibling.join("secret"), root.join("sibling-prefix")).unwrap();
    symlink(alias.join("healthy"), root.join("undeclared-alias")).unwrap();
    symlink("sibling-prefix", root.join("relative-outside")).unwrap();
    symlink(
        root.join("relative-outside"),
        root.join("absolute-outside-chain"),
    )
    .unwrap();
    symlink("..", root.join("deep/hop")).unwrap();
    symlink(
        root.join("deep/hop/../outside"),
        root.join("uncollapsed-escape"),
    )
    .unwrap();
    symlink(root.join("cycle"), root.join("cycle")).unwrap();
    let mut source_endpoint = endpoint(&root);
    let manifest = source_endpoint.scan().unwrap();
    for rejected in [
        "sibling-prefix",
        "undeclared-alias",
        "relative-outside",
        "absolute-outside-chain",
        "uncollapsed-escape",
        "cycle",
    ] {
        assert!(!manifest.contains_key(&path(rejected)), "{rejected}");
        let issue = source_endpoint
            .scan_issues()
            .iter()
            .find(|issue| issue.path == path(rejected))
            .unwrap();
        assert_eq!(
            issue.code,
            ScanIssueCode::UnsafeLink,
            "{rejected}: {issue:?}"
        );
        assert!(
            issue.message.starts_with("Cannot sync symlink:"),
            "{issue:?}"
        );
        assert!(issue.message.contains("target:"), "{issue:?}");
        assert!(issue.message.len() <= 256, "{issue:?}");
    }
    assert!(source_endpoint.deferred_paths().is_empty());
    let mut guest_endpoint = endpoint(&guest);
    let mut coordinator = Coordinator::open(
        &temp.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    coordinator
        .synchronize(
            "vm",
            &mut source_endpoint,
            &mut guest_endpoint,
            Direction::HostToVm,
        )
        .unwrap();
    assert_eq!(std::fs::read(guest.join("healthy")).unwrap(), b"healthy");
    assert!(std::fs::symlink_metadata(guest.join("relative-outside")).is_err());
    assert_eq!(std::fs::read(sibling.join("secret")).unwrap(), b"outside");
}

#[test]
fn unsafe_target_diagnostic_is_escaped_bounded_and_cause_first() {
    let root = tempfile::tempdir().unwrap();
    let mut target = b"/outside/\x1b[2J\n".to_vec();
    target.extend(vec![b'\\'; 200]);
    symlink(
        std::ffi::OsStr::from_bytes(&target),
        root.path().join("link"),
    )
    .unwrap();
    let mut endpoint = endpoint(root.path());
    assert!(endpoint.scan().unwrap().is_empty());
    let issue = &endpoint.scan_issues()[0];
    assert_eq!(issue.code, ScanIssueCode::UnsafeLink);
    assert!(
        issue
            .message
            .starts_with("Cannot sync symlink: target is outside this mount")
    );
    assert!(issue.message.contains("target: /outside/"));
    assert!(issue.message.contains("x1b"));
    assert!(issue.message.ends_with("...)."));
    assert!(
        issue.message.len() <= 256,
        "{}: {}",
        issue.message.len(),
        issue.message
    );
    assert!(!issue.message.bytes().any(|byte| byte.is_ascii_control()));
}
