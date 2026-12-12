use super::snapshot::XATTR;
use super::*;
use crate::corpus::{set_xattr, special, tree, write_file};
use std::os::unix::fs::symlink;

fn options() -> Options {
    Options {
        file_timestamps: true,
        ..Options::default()
    }
}

#[test]
fn snapshot_records_links_modes_xattrs_and_hardlink_groups() {
    let root = tempfile::tempdir().unwrap();
    tree(root.path(), 3, 32, false, false, false).unwrap();
    symlink("d0000/f000000", root.path().join("link")).unwrap();
    std::fs::hard_link(root.path().join("d0000/f000001"), root.path().join("hard")).unwrap();
    let xattr = set_xattr(&root.path().join("d0000/f000002"), XATTR, b"7").is_ok();
    let actual = snapshot(root.path(), &options()).unwrap();
    assert_eq!(actual[&encode(b"link")]["kind"], "symlink");
    assert_eq!(actual[&encode(b"link")]["target"], encode(b"d0000/f000000"));
    assert_eq!(actual[&encode(b"d0000")]["kind"], "directory");
    assert_eq!(actual[&encode(b"d0000/f000000")]["mode"], 0o644);
    let group = encode(b"d0000/f000001");
    assert_eq!(actual[&encode(b"hard")]["hardlink_group"], group);
    assert_eq!(actual[&encode(b"d0000/f000001")]["hardlink_group"], group);
    if xattr {
        assert_eq!(
            actual[&encode(b"d0000/f000002")]["xattrs"][XATTR],
            encode(b"7")
        );
    }
    assert!(actual[&encode(b"d0000/f000000")]["modified_ns"].is_u64());
}

#[test]
fn snapshot_skips_sockets_ignored_prefixes_and_oversized_files() {
    let root = tempfile::tempdir().unwrap();
    let _held = special(root.path(), "sockets", 16 << 20).unwrap();
    std::fs::create_dir(root.path().join("ignored")).unwrap();
    write_file(&root.path().join("ignored/x"), 4, 1, false).unwrap();
    write_file(&root.path().join("ignored-not"), 4, 1, false).unwrap();
    write_file(&root.path().join("big"), 100, 1, false).unwrap();
    let chosen = Options {
        ignored: vec![b"ignored".to_vec()],
        max_file_bytes: Some(64),
        file_timestamps: false,
    };
    let actual = snapshot(root.path(), &chosen).unwrap();
    assert!(!actual.keys().any(|key| key == &encode(b"socket-000")));
    assert!(
        !actual.contains_key(&encode(b"ignored")) && !actual.contains_key(&encode(b"ignored/x"))
    );
    assert!(actual.contains_key(&encode(b"ignored-not")));
    assert!(!actual.contains_key(&encode(b"big")));
}

#[test]
fn mismatch_names_missing_extra_and_changed_fields() {
    let root = tempfile::tempdir().unwrap();
    tree(root.path(), 2, 16, false, false, false).unwrap();
    let expected = snapshot(root.path(), &options()).unwrap();
    std::fs::remove_file(root.path().join("d0000/f000000")).unwrap();
    write_file(&root.path().join("extra"), 4, 9, false).unwrap();
    write_file(&root.path().join("d0000/f000001"), 16, 99, false).unwrap();
    let error = verify(root.path(), &expected, &options()).unwrap_err();
    assert!(error.message.starts_with("independent filesystem oracle"));
    let actual = snapshot(root.path(), &options()).unwrap();
    let report = mismatch(&expected, &actual);
    assert_eq!(
        report["counts"],
        serde_json::json!({"missing": 1, "extra": 1, "changed": 1})
    );
    assert_eq!(report["differences"][0]["field"], "sha256");
}

#[test]
fn storage_counts_hardlinks_once_and_sparse_allocation() {
    let root = tempfile::tempdir().unwrap();
    let _ = special(root.path(), "sparse", 16 << 20).unwrap();
    std::fs::hard_link(root.path().join("sparse"), root.path().join("again")).unwrap();
    let bytes = storage_bytes(root.path());
    let logical = bytes["logical_bytes"].as_u64().unwrap();
    assert_eq!(logical, (16 << 20) + 8 * 1024);
    assert!(bytes["allocated_bytes"].as_u64().unwrap() < logical);
}
