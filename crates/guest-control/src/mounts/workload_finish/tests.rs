use super::publish_warning;
use std::{
    fs::{self, File},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

fn metadata(path: &std::path::Path) -> (u64, u64, u32, u32, u32) {
    let value = fs::metadata(path).unwrap();
    (
        value.dev(),
        value.ino(),
        value.uid(),
        value.gid(),
        value.mode(),
    )
}

#[test]
fn warning_publication_preserves_directory_and_unrelated_output() {
    for mode in [0o755, 0o700] {
        let output = tempfile::tempdir().unwrap();
        fs::set_permissions(output.path(), fs::Permissions::from_mode(mode)).unwrap();
        let sibling = output.path().join("exit-code");
        fs::write(&sibling, b"11\n").unwrap();
        let directory_before = metadata(output.path());
        let sibling_before = metadata(&sibling);
        publish_warning(File::open(output.path()).unwrap()).unwrap();
        assert_eq!(metadata(output.path()), directory_before);
        assert_eq!(metadata(&sibling), sibling_before);
        assert_eq!(fs::read(sibling).unwrap(), b"11\n");
        let warning = output.path().join("mount-sync-warning");
        assert_eq!(fs::read(&warning).unwrap(), b"final-sync-incomplete\n");
        assert_eq!(fs::metadata(warning).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 2);
    }
}

#[test]
fn warning_replacement_does_not_follow_existing_symlinks_or_hardlinks() {
    for hardlink in [false, true] {
        let output = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sentinel = outside.path().join("sentinel");
        let target = output.path().join("mount-sync-warning");
        fs::write(&sentinel, b"outside\n").unwrap();
        let before = metadata(&sentinel);
        if hardlink {
            fs::hard_link(&sentinel, &target).unwrap();
        } else {
            symlink(&sentinel, &target).unwrap();
        }
        publish_warning(File::open(output.path()).unwrap()).unwrap();
        assert_eq!(fs::read(&sentinel).unwrap(), b"outside\n");
        assert_eq!(metadata(&sentinel), before);
        assert_eq!(fs::read(&target).unwrap(), b"final-sync-incomplete\n");
        assert_ne!(fs::metadata(target).unwrap().ino(), before.1);
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 1);
    }
}

#[test]
fn warning_publication_uses_the_pinned_directory_after_path_replacement() {
    let root = tempfile::tempdir().unwrap();
    let original = root.path().join("output");
    let renamed = root.path().join("previous");
    let outside = root.path().join("outside");
    fs::create_dir(&original).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), b"outside\n").unwrap();
    let directory = File::open(&original).unwrap();
    let before = metadata(&original);
    fs::rename(&original, &renamed).unwrap();
    symlink(&outside, &original).unwrap();
    publish_warning(directory).unwrap();
    assert_eq!(metadata(&renamed), before);
    assert_eq!(
        fs::read(renamed.join("mount-sync-warning")).unwrap(),
        b"final-sync-incomplete\n"
    );
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"outside\n");
    assert_eq!(fs::read_dir(outside).unwrap().count(), 1);
}

#[test]
fn failed_warning_rename_removes_the_temporary_file() {
    let output = tempfile::tempdir().unwrap();
    let blocked = output.path().join("mount-sync-warning");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("sentinel"), b"retained\n").unwrap();
    let before = metadata(&blocked);
    assert!(publish_warning(File::open(output.path()).unwrap()).is_err());
    assert_eq!(metadata(&blocked), before);
    assert_eq!(fs::read(blocked.join("sentinel")).unwrap(), b"retained\n");
    let names: Vec<_> = fs::read_dir(output.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["mount-sync-warning"]);
}
