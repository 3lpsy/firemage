use super::ensure_xattr_read;
use std::io;

#[test]
fn xattr_read_races_keep_typed_changes_and_real_failures_keep_their_cause() {
    for read in [
        Ok(3),
        Err(io::Error::from_raw_os_error(libc::ERANGE)),
        Err(io::Error::from_raw_os_error(libc::ENODATA)),
    ] {
        assert!(firemage_mount_sync::is_changed(
            &ensure_xattr_read(read, 4).unwrap_err()
        ));
    }
    for code in [libc::EACCES, libc::EIO] {
        let error = ensure_xattr_read(Err(io::Error::from_raw_os_error(code)), 4).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(code));
        assert!(!firemage_mount_sync::is_changed(&error));
    }
    ensure_xattr_read(Ok(4), 4).unwrap();
}
