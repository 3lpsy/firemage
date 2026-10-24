use super::*;
use firemage_mount_types::{Limits, Permissions};
use std::os::unix::fs::symlink;

#[test]
fn replaced_chain_link_is_changed_after_fresh_root_relative_recheck() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("dir")).unwrap();
    std::fs::write(root.path().join("dir/data"), b"kept").unwrap();
    symlink("dir", root.path().join("hop")).unwrap();
    let endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let mut replaced = false;
    let error = endpoint
        .ensure_link_chain_with(
            &RelativePath::new(b"link").unwrap(),
            b"hop/data",
            &mut |component| {
                if component.as_bytes() == b"hop" && !replaced {
                    std::fs::remove_file(root.path().join("hop")).unwrap();
                    symlink("/outside", root.path().join("hop")).unwrap();
                    replaced = true;
                }
            },
        )
        .unwrap_err();
    assert!(replaced);
    assert!(firemage_mount_sync::is_changed(&error), "{error}");
    assert!(!is_unsafe_link(&error));
}

#[test]
fn cancellation_during_chain_proof_keeps_its_typed_cause() {
    let root = tempfile::tempdir().unwrap();
    symlink("missing", root.path().join("hop")).unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let context = firemage_mount_sync::OperationContext::new(&Limits::default(), None).unwrap();
    endpoint.operation = Some(context.clone());
    let error = endpoint
        .ensure_link_chain_with(&RelativePath::new(b"link").unwrap(), b"hop", &mut |_| {
            context.cancel()
        })
        .unwrap_err();
    assert_eq!(
        firemage_mount_sync::work_interruption_kind(&error),
        Some(firemage_mount_sync::WorkInterruption::Canceled)
    );
}

#[test]
fn replaced_ancestor_is_changed_only_after_a_chain_link_was_observed() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("deep")).unwrap();
    std::fs::write(root.path().join("deep/data"), b"kept").unwrap();
    std::fs::write(outside.path().join("data"), b"outside").unwrap();
    symlink("data", root.path().join("deep/hop")).unwrap();
    let endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let mut replaced = false;
    let error = endpoint
        .ensure_link_chain_with(
            &RelativePath::new(b"link").unwrap(),
            b"deep/hop",
            &mut |component| {
                if component.as_bytes() == b"deep/data" {
                    std::fs::rename(root.path().join("deep"), root.path().join("saved")).unwrap();
                    symlink(outside.path(), root.path().join("deep")).unwrap();
                    replaced = true;
                }
            },
        )
        .unwrap_err();
    assert!(replaced);
    assert!(firemage_mount_sync::is_changed(&error), "{error}");
    assert!(!is_unsafe_link(&error));
    assert_eq!(
        std::fs::read(outside.path().join("data")).unwrap(),
        b"outside"
    );
    // The same inaccessible ancestor on the first lookup has no earlier observation.
    let error = endpoint
        .ensure_link_chain(&RelativePath::new(b"deep/link").unwrap(), b"hop")
        .unwrap_err();
    assert!(!firemage_mount_sync::is_changed(&error), "{error}");
    assert!(
        [libc::ENOTDIR, libc::ELOOP, libc::EXDEV]
            .into_iter()
            .any(|code| error.kind() == io::Error::from_raw_os_error(code).kind()),
        "{error}"
    );
    assert!(!is_unsafe_link(&error));
}
