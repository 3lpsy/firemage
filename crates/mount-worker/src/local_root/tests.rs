use super::*;
use crate::control::{self, Command};
use std::os::unix::{fs::symlink, net::UnixDatagram};

#[test]
fn pinned_root_carries_canonical_non_utf8_spelling_through_private_initialize() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join(std::ffi::OsStr::from_bytes(b"root-\xff"));
    std::fs::create_dir(&root).unwrap();
    let alias = temp.path().join("alias");
    symlink(temp.path(), &alias).unwrap();
    let input = alias.join(root.file_name().unwrap());
    let stat = std::fs::metadata(&root).unwrap();
    let (file, spelling) = open(&input, Some((stat.dev(), stat.ino()))).unwrap();
    assert_eq!(file.metadata().unwrap().ino(), stat.ino());
    assert_eq!(
        spelling,
        std::fs::canonicalize(&root).unwrap().as_os_str().as_bytes()
    );
    let (parent, child) = UnixDatagram::pair().unwrap();
    let command = Command::Initialize {
        definition: Box::new(
            serde_json::from_value(serde_json::json!({
                "name":"remote", "source":{"kind":"remote", "endpoint_id":"client"}
            }))
            .unwrap(),
        ),
        pending_ignores: Vec::new(),
        local_root: Some(spelling.clone()),
        audit_seconds: 300,
    };
    control::send(&parent, &command, None).unwrap();
    let (command, fd): (Command, _) = control::receive(&child).unwrap();
    let Command::Initialize {
        local_root,
        definition,
        ..
    } = command
    else {
        panic!("wrong command")
    };
    assert_eq!(local_root.unwrap(), spelling);
    assert!(matches!(
        definition.source,
        firemage_mount_types::MountSource::Remote { .. }
    ));
    assert!(fd.is_none());
    assert!(
        open(&root, Some((stat.dev(), stat.ino()))).is_err(),
        "source lock must stay held"
    );
}

#[test]
fn missing_or_replaced_identity_and_final_symlink_never_authorize_a_root() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let stat = std::fs::metadata(other.path()).unwrap();
    assert!(open(root.path(), None).is_err());
    assert!(open(root.path(), Some((stat.dev(), stat.ino()))).is_err());
    let alias = other.path().join("alias");
    symlink(root.path(), &alias).unwrap();
    let stat = std::fs::metadata(root.path()).unwrap();
    assert!(open(&alias, Some((stat.dev(), stat.ino()))).is_err());
    assert!(open(root.path(), Some((stat.dev(), stat.ino()))).is_ok());
}
