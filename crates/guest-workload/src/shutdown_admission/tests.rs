#![allow(unsafe_code)]
use super::*;
use std::os::unix::{
    fs::{PermissionsExt, symlink},
    process::CommandExt,
};

fn admission(directory: &std::path::Path, boot: u8) -> Admission {
    Admission {
        directory: File::open(directory).unwrap(),
        boot: [boot; 36],
    }
}

#[test]
fn shutdown_marker_is_boot_bound_and_checked_again_before_exec() {
    let directory = tempfile::tempdir().unwrap();
    let owner = unsafe { libc::geteuid() };
    let first = admission(directory.path(), b'a');
    assert!(first.ensure_running_as(owner).is_ok());
    first.publish().unwrap();
    assert_eq!(
        first.ensure_running_as(owner).unwrap_err().raw_os_error(),
        Some(libc::ESHUTDOWN)
    );
    let next = admission(directory.path(), b'b');
    assert!(next.ensure_running_as(owner).is_ok());
    let mut child = std::process::Command::new("/bin/sh");
    child.arg("-c").arg("exit 0");
    unsafe {
        child.pre_exec(move || next.ensure_running_as(owner));
    }
    admission(directory.path(), b'b').publish().unwrap();
    assert_eq!(
        child.spawn().unwrap_err().raw_os_error(),
        Some(libc::ESHUTDOWN)
    );
}

#[test]
fn marker_rejects_unsafe_files_without_following_or_blocking() {
    let directory = tempfile::tempdir().unwrap();
    let entry = directory.path().join("shutdown");
    let admission = admission(directory.path(), b'a');
    let owner = unsafe { libc::geteuid() };
    std::fs::write(&entry, b"short").unwrap();
    assert!(admission.ensure_running_as(owner).is_err());
    std::fs::write(&entry, [b'b'; 36]).unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(admission.ensure_running_as(owner).is_err());
    std::fs::remove_file(&entry).unwrap();
    symlink("outside", &entry).unwrap();
    assert!(admission.ensure_running_as(owner).is_err());
    std::fs::remove_file(&entry).unwrap();
    let path = std::ffi::CString::new(entry.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    assert!(admission.ensure_running_as(owner).is_err());
}
