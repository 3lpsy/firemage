#![allow(unsafe_code)]
use super::*;
use std::os::unix::fs::symlink;

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().mode() & 0o777
}

#[test]
fn unsafe_paths_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target.log");
    std::fs::write(&target, "").unwrap();
    let link = directory.path().join("link.log");
    symlink(&target, &link).unwrap();
    let fifo = directory.path().join("fifo.log");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let hard = directory.path().join("hard.log");
    std::fs::hard_link(&target, &hard).unwrap();
    for path in [
        hard,
        PathBuf::from("relative.log"),
        directory.path().join("sub/../target.log"),
        directory.path().join("missing/firemage.log"),
        directory.path().to_owned(),
        link,
        fifo,
    ] {
        assert!(LogFile::open(&path).is_err(), "{}", path.display());
    }
}

#[test]
fn files_are_private_and_appended() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("firemage.log");
    LogFile::open(&path).unwrap().write(b"one\n");
    assert_eq!(mode(&path), 0o600);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    LogFile::open(&path).unwrap().write(b"two\n");
    assert_eq!(mode(&path), 0o600);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
}

#[test]
fn rotation_by_rename_reopens_the_path() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("firemage.log");
    let rotated = directory.path().join("firemage.log.1");
    let mut file = LogFile::open(&path).unwrap();
    file.write(b"before\n");
    std::fs::rename(&path, &rotated).unwrap();
    file.checked -= RECHECK;
    file.write(b"after\n");
    assert_eq!(std::fs::read_to_string(&rotated).unwrap(), "before\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "after\n");
}

#[test]
fn a_failed_reopen_keeps_the_old_file_and_reports_once() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("firemage.log");
    let rotated = directory.path().join("firemage.log.1");
    let mut file = LogFile::open(&path).unwrap();
    std::fs::rename(&path, &rotated).unwrap();
    std::fs::create_dir(&path).unwrap();
    file.checked -= RECHECK;
    file.write(b"kept\n");
    let reported = file.reported.expect("failure reported");
    file.checked -= RECHECK;
    file.write(b"again\n");
    assert_eq!(file.reported, Some(reported));
    assert_eq!(std::fs::read_to_string(&rotated).unwrap(), "kept\nagain\n");
}
