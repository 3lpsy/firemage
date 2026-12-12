#![allow(unsafe_code)]
use super::*;

#[test]
fn only_immutable_exact_length_payloads_are_accepted() -> Result<()> {
    let (fd, length) = seal_bytes(b"private reply")?;
    let duplicate = fd.try_clone()?;
    assert_eq!(
        unsafe { libc::write(duplicate.as_raw_fd(), b"x".as_ptr().cast(), 1) },
        -1
    );
    assert_eq!(read_bytes(fd, length)?, b"private reply");
    let (fd, length) = seal_bytes(b"private reply")?;
    assert!(read_bytes(fd, length - 1).is_err());
    let ordinary = std::fs::File::open("/dev/null")?;
    assert!(read_bytes(ordinary.into(), 0).is_err());
    let raw = unsafe {
        libc::memfd_create(
            c"unsealed-test".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    ensure!(raw >= 0, "test memfd unavailable");
    assert!(read_bytes(unsafe { OwnedFd::from_raw_fd(raw) }, 0).is_err());
    Ok(())
}
