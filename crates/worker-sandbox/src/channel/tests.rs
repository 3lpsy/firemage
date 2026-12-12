#![allow(unsafe_code)]
use super::*;

#[test]
fn descriptors_are_owned_and_close_on_exec() {
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    let file = std::fs::File::open("/dev/null").unwrap();
    send(&sender, b"request", Some(file.as_raw_fd())).unwrap();
    let (message, descriptor) = receive(&receiver, 64).unwrap();
    assert_eq!(message, b"request");
    let descriptor = descriptor.unwrap();
    assert_ne!(descriptor.as_raw_fd(), file.as_raw_fd());
    let flags = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GETFD) };
    assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
    drop(file);
    assert!(unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GETFD) } >= 0);
}

#[test]
fn truncated_payloads_and_multiple_descriptors_are_rejected() {
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    let file = std::fs::File::open("/dev/null").unwrap();
    send(&sender, b"oversized", Some(file.as_raw_fd())).unwrap();
    assert!(receive(&receiver, 4).is_err());
    let mut bytes = [1u8];
    let mut iov = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = [0usize; 8];
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = unsafe { libc::CMSG_SPACE((2 * size_of::<RawFd>()) as u32) } as usize;
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN((2 * size_of::<RawFd>()) as u32) as usize;
        let descriptors = libc::CMSG_DATA(header).cast::<RawFd>();
        descriptors.write(file.as_raw_fd());
        descriptors.add(1).write(file.as_raw_fd());
        assert_eq!(
            libc::sendmsg(sender.as_raw_fd(), &message, libc::MSG_NOSIGNAL),
            1
        );
    }
    assert!(receive(&receiver, 64).is_err());
    send(&sender, b"valid", None).unwrap();
    let (message, descriptor) = receive(&receiver, 64).unwrap();
    assert_eq!(message, b"valid");
    assert!(descriptor.is_none());
}
