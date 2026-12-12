#![cfg(test)]
#![allow(unsafe_code)]
use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::Command,
};

#[test]
fn usbfs_ioctl_filter_binds_commands_to_one_device_fd() {
    if std::env::var_os("FIREMAGE_USBFS_FILTER_CHILD").is_some() {
        let file = std::fs::File::open("/dev/null").unwrap();
        let other = std::fs::File::open("/dev/null").unwrap();
        let (stream, _) = std::os::unix::net::UnixStream::pair().unwrap();
        let (control, parent) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let raw = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 16) };
        assert!(raw >= 16);
        let device = unsafe { OwnedFd::from_raw_fd(raw) };
        if unsafe { libc::geteuid() } == 0 {
            assert_eq!(unsafe { libc::setgroups(0, std::ptr::null()) }, 0);
            assert_eq!(unsafe { libc::setgid(65534) }, 0);
            assert_eq!(unsafe { libc::setuid(65534) }, 0);
        }
        firemage_worker_sandbox::confine_usbfs(device.as_raw_fd(), 128).unwrap();
        stream.set_nonblocking(true).unwrap();
        assert_eq!(control.send(b"ready").unwrap(), 5);
        let mut ready = [0; 5];
        assert_eq!(parent.recv(&mut ready).unwrap(), 5);
        assert_eq!(&ready, b"ready");
        let message: libc::msghdr = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::sendmsg(3, &message, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        );
        // ENOTTY proves the allowed request reached the kernel; EPERM proves seccomp stopped it.
        let result = |fd, command: libc::c_ulong| {
            assert_eq!(
                unsafe { libc::ioctl(fd, command, std::ptr::null_mut::<u8>()) },
                -1
            );
            std::io::Error::last_os_error().raw_os_error().unwrap()
        };
        assert_eq!(result(device.as_raw_fd(), 0x5514), libc::ENOTTY);
        assert_eq!(result(other.as_raw_fd(), 0x5514), libc::EPERM);
        assert_eq!(result(device.as_raw_fd(), 0x80045518), libc::EPERM);
        assert_eq!(result(device.as_raw_fd(), 0xc0105512), libc::EPERM);
        std::process::exit(0);
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "usbfs_ioctl_filter_binds_commands_to_one_device_fd",
            "--nocapture",
        ])
        .env("FIREMAGE_USBFS_FILTER_CHILD", "1")
        .status()
        .unwrap();
    assert!(status.success(), "USBFS seccomp child failed: {status}");
}
