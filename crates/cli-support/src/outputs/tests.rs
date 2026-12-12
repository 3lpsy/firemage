use super::{directory, files::OutputDirectory};
use std::{os::unix::fs::PermissionsExt, path::Path};

#[test]
fn output_parent_links_cannot_redirect_writes_outside_the_base() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("outputs");
    let outside = root.path().join("outside");
    std::fs::create_dir(&base).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let victim = outside.join("result");
    std::fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, base.join("build")).unwrap();
    assert!(OutputDirectory::open(&base, "build", None).is_err());
    std::fs::remove_file(base.join("build")).unwrap();

    let destination = OutputDirectory::open(&base, "build", None).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("build/nested")).unwrap();
    assert!(destination.write("nested/result", b"guest output").is_err());
    std::os::unix::fs::symlink(&outside, base.join("build/3")).unwrap();
    assert!(OutputDirectory::open(&base, "build", Some(3)).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
}

#[test]
fn output_directory_replacement_cannot_redirect_an_open_destination() {
    let root = tempfile::tempdir().unwrap();
    let destination = OutputDirectory::open(root.path(), "build", None).unwrap();
    let outside = root.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::rename(root.path().join("build"), root.path().join("original")).unwrap();
    std::os::unix::fs::symlink(&outside, root.path().join("build")).unwrap();
    destination.write("nested/result", b"guest output").unwrap();
    assert!(!outside.join("nested").exists());
    assert_eq!(
        std::fs::read(root.path().join("original/nested/result")).unwrap(),
        b"guest output"
    );
}

#[test]
fn created_directories_are_private_and_existing_ones_keep_their_mode() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("out");
    std::fs::create_dir(&base).unwrap();
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
    OutputDirectory::open(&base, "build", Some(3)).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&base), 0o755);
    assert_eq!(mode(&base.join("build")), 0o700);
    assert_eq!(mode(&base.join("build").join("3")), 0o700);
}

#[test]
fn layout_nests_run_numbers_and_refuses_names_that_leave_the_base() {
    let base = Path::new("out");
    assert_eq!(
        directory(base, "build", Some(3)).unwrap(),
        Path::new("out/build/3")
    );
    assert_eq!(
        directory(base, "shell", None).unwrap(),
        Path::new("out/shell")
    );
    for bad in ["..", "../x", "a/b", "", "/abs"] {
        assert!(directory(base, bad, None).is_err(), "{bad}");
    }
}
#[test]
fn output_replacement_is_private_and_does_not_follow_leaf_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let victim = root.path().join("unrelated");
    std::fs::write(&victim, b"keep").unwrap();
    let destination = OutputDirectory::open(root.path(), "build", None).unwrap();
    let output = root.path().join("build/output");
    std::os::unix::fs::symlink(&victim, &output).unwrap();
    destination.write("output", b"guest secret").unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    assert_eq!(std::fs::read(&output).unwrap(), b"guest secret");
    assert!(
        !std::fs::symlink_metadata(&output)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
