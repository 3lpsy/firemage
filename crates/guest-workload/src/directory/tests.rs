use super::directory_at;
use std::{
    fs::File,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

#[test]
fn private_state_refuses_symlinks_and_writable_existing_directories() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path(), root.path().join("state")).unwrap();
    assert!(directory_at(File::open(root.path()).unwrap(), "state", true).is_err());
    std::fs::remove_file(root.path().join("state")).unwrap();
    std::fs::create_dir(root.path().join("state")).unwrap();
    std::fs::set_permissions(
        root.path().join("state"),
        std::fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    assert!(directory_at(File::open(root.path()).unwrap(), "state", true).is_err());
    assert_eq!(
        std::fs::metadata(root.path().join("state")).unwrap().mode() & 0o777,
        0o777
    );
    std::fs::remove_dir(root.path().join("state")).unwrap();
    let result = directory_at(File::open(root.path()).unwrap(), "state", true);
    if unsafe { libc::geteuid() } == 0 {
        assert_eq!(result.unwrap().metadata().unwrap().mode() & 0o777, 0o700);
    } else {
        assert!(result.is_err());
    }
}
