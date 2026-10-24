use super::*;
use firemage_mount_types::{Limits, Permissions};

fn endpoint(path: &std::path::Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, Limits::default(), Permissions::default()).unwrap()
}

#[test]
fn unsupported_xattrs_fail_before_admitting_an_unwritable_guest() {
    let root = tempfile::tempdir().unwrap();
    let result = endpoint(root.path())
        .with_root_identity_using(|_, _| Err(io::Error::from_raw_os_error(libc::ENOTSUP)));
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("unsupported destination admitted"),
    };
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("user extended attributes"));
}

#[test]
fn permission_errors_do_not_fall_back_to_a_fresh_identity() {
    let root = tempfile::tempdir().unwrap();
    for errno in [libc::EACCES, libc::EPERM] {
        let result = endpoint(root.path())
            .with_root_identity_using(|_, _| Err(io::Error::from_raw_os_error(errno)));
        match result {
            Err(error) => assert_eq!(error.raw_os_error(), Some(errno)),
            Ok(_) => panic!("permission error unexpectedly accepted"),
        }
    }
}
