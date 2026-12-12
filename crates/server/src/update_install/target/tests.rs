use super::*;
use std::{io::Write, process::Command};

fn fixture(directory: &Path) -> Target {
    let path = directory.join("firemage");
    std::fs::copy("/bin/true", &path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    Target {
        path,
        directory: File::open(directory).unwrap(),
        name: "firemage".into(),
        identity: (metadata.dev(), metadata.ino()),
        mode: metadata.mode() & 0o777,
    }
}

#[test]
fn replacement_closes_writer_preserves_mode_and_can_restore_failed_exec() {
    let directory = tempfile::tempdir().unwrap();
    let target = fixture(directory.path());
    let previous = target.previous().unwrap();
    let mut stage = target.stage().unwrap();
    std::io::copy(&mut File::open("/bin/false").unwrap(), stage.as_file_mut()).unwrap();
    stage
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(target.mode))
        .unwrap();
    stage.as_file().sync_all().unwrap();
    let stage = stage.into_temp_path();
    assert_eq!(Command::new(&stage).status().unwrap().code(), Some(1));
    target.replace(&stage).unwrap();
    assert_eq!(Command::new(&target.path).status().unwrap().code(), Some(1));
    assert_eq!(
        std::fs::metadata(&target.path).unwrap().mode() & 0o777,
        0o750
    );
    assert!(target.ensure_current().is_err());
    let mut invalid = target.stage().unwrap();
    invalid.write_all(b"invalid executable").unwrap();
    invalid
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(target.mode))
        .unwrap();
    let invalid = invalid.into_temp_path();
    target.replace(&invalid).unwrap();
    assert_eq!(
        Command::new(&target.path)
            .spawn()
            .unwrap_err()
            .raw_os_error(),
        Some(libc::ENOEXEC)
    );
    target.replace(&previous).unwrap();
    assert!(Command::new(&target.path).status().unwrap().success());
    assert_eq!(
        std::fs::metadata(&target.path).unwrap().mode() & 0o777,
        0o750
    );
}

#[test]
fn swapped_or_symlinked_target_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let target = fixture(directory.path());
    std::fs::rename(&target.path, directory.path().join("old")).unwrap();
    std::os::unix::fs::symlink("old", &target.path).unwrap();
    assert!(target.ensure_current().is_err());
    assert!(target.previous().is_err());
    assert!(is_mount_point(
        b"10 1 8:1 / /opt/my\\040bin/firemage rw - ext4 /dev/a rw\n",
        Path::new("/opt/my bin/firemage")
    ));
    assert!(!is_mount_point(
        b"10 1 8:1 / /opt/bin rw - ext4 /dev/a rw\n",
        Path::new("/opt/bin/firemage")
    ));
}

#[tokio::test]
async fn dropping_pending_install_removes_stage_before_closing_directory() {
    let directory = tempfile::tempdir().unwrap();
    let target = fixture(directory.path());
    let stage = target.stage().unwrap();
    let visible = directory.path().join(stage.path().file_name().unwrap());
    let gate = firemage_runtime_host::OperationGate::default();
    let install = crate::update_install::controller::Install {
        staged: stage.into_temp_path(),
        target,
        version: "1.0.0".into(),
        _freeze: gate.freeze().await.unwrap(),
    };
    assert!(visible.is_file());
    assert!(gate.enter().is_err());
    drop(install);
    assert!(!visible.exists());
    assert!(gate.enter().is_ok());
}
