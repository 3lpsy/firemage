use super::ensure_supervisor;
use std::{fs, path::Path};

fn process_tree() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for directory in ["self", "1"] {
        fs::create_dir(root.path().join(directory)).unwrap();
    }
    fs::write(root.path().join("self/exe"), b"helper").unwrap();
    fs::hard_link(root.path().join("self/exe"), root.path().join("1/exe")).unwrap();
    fs::write(
        root.path().join("1/cmdline"),
        b"/firemage-guest\0--workload\0/bin/sh\0",
    )
    .unwrap();
    status(root.path(), "0\t0\t0\t0", 1 << (libc::SIGTERM - 1));
    root
}

fn status(root: &Path, uids: &str, caught: u64) {
    fs::write(
        root.join("1/status"),
        format!("Name:\tfiremage-guest\nUid:\t{uids}\nSigCgt:\t{caught:016x}\n"),
    )
    .unwrap();
}

#[test]
fn shutdown_requires_the_current_helper_in_supervisor_mode_with_a_root_signal_handler() {
    let tree = process_tree();
    let root = tree.path();
    ensure_supervisor(root).unwrap();
    for uids in ["1000\t1000\t1000\t1000", "0\t1000\t0\t0", "0\t0\t0"] {
        status(root, uids, 1 << (libc::SIGTERM - 1));
        assert!(ensure_supervisor(root).is_err());
    }
    status(root, "0\t0\t0\t0", 0);
    assert!(
        ensure_supervisor(root).is_err(),
        "startup before handler installation is unavailable"
    );
    status(root, "0\t0\t0\t0", 1 << (libc::SIGTERM - 1));
    for cmdline in [
        b"firemage-guest\0--control\0".as_slice(),
        b"sh\0-c\0--workload\0",
        b"firemage-guest\0--workload-imposter\0",
    ] {
        fs::write(root.join("1/cmdline"), cmdline).unwrap();
        assert!(ensure_supervisor(root).is_err());
    }
    fs::write(root.join("1/cmdline"), b"firemage-guest\0--workload\0").unwrap();
    fs::remove_file(root.join("1/exe")).unwrap();
    fs::write(root.join("1/exe"), b"helper").unwrap();
    assert!(
        ensure_supervisor(root).is_err(),
        "a matching name and contents do not establish executable identity"
    );
}

#[test]
fn process_metadata_is_bounded_and_missing_identity_is_unavailable() {
    let tree = process_tree();
    fs::write(tree.path().join("1/cmdline"), vec![b'x'; 16_385]).unwrap();
    assert!(ensure_supervisor(tree.path()).is_err());
    fs::remove_file(tree.path().join("1/exe")).unwrap();
    assert!(ensure_supervisor(tree.path()).is_err());
}
