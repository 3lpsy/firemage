#![allow(unsafe_code)]
use super::*;
use std::os::{
    fd::AsRawFd,
    unix::{
        fs::PermissionsExt,
        net::{UnixDatagram, UnixListener},
    },
};

#[test]
fn grant_validation_requires_exact_owners_paths_and_non_root_clients() {
    let mut grant = Grant {
        name: "test".into(),
        path: "/run/test".into(),
        owners: vec!["11111111-1111-4111-8111-111111111111".into()],
        uid: 1000,
        gid: 1000,
        peer_uid: Some(0),
    };
    validate_grants(&[grant.clone()]).unwrap();
    assert!(
        authorize(
            &[grant.clone()],
            &ReservedPeers::default(),
            "22222222-2222-4222-8222-222222222222",
            "test"
        )
        .is_err()
    );
    assert!(validate_grants(&[grant.clone(), grant.clone()]).is_err());
    for path in [
        "relative",
        "/run/../test",
        "/run/./test",
        "/run//test",
        "/",
        "@test",
    ] {
        grant.path = path.into();
        assert!(validate_grants(&[grant.clone()]).is_err());
    }
    grant.path = "/run/test".into();
    for uid in [0, u32::MAX] {
        grant.uid = uid;
        assert!(validate_grants(&[grant.clone()]).is_err());
    }
}

#[test]
fn ipc_rejects_truncation_and_malformed_payloads_without_retaining_descriptors() {
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    let file = std::fs::File::open("/dev/null").unwrap();
    channel::send(&sender, b"ok", Some(file.as_raw_fd())).unwrap();
    let (data, fds) = channel::receive(&receiver).unwrap();
    assert_eq!(data, b"ok");
    assert_eq!(fds.len(), 1);
    drop(fds);
    sender.send(&vec![0; channel::MAX + 1]).unwrap();
    assert!(channel::receive(&receiver).is_err());
}

#[test]
#[ignore = "requires a home directory without shared-writable ancestors"]
fn path_checks_reject_writable_ancestors_symlinks_and_preserve_a_pinned_leaf() {
    let peer = unsafe { libc::getuid() };
    let base = if peer == 0 {
        std::path::PathBuf::from("/run")
    } else {
        std::env::var_os("HOME").unwrap().into()
    };
    let directory = tempfile::tempdir_in(base).unwrap();
    let path = directory.path().join("socket");
    let original = UnixListener::bind(&path).unwrap();
    let pinned = path::pin(&path, peer).unwrap();
    std::fs::remove_file(&path).unwrap();
    let replacement = UnixListener::bind(&path).unwrap();
    replacement.set_nonblocking(true).unwrap();
    let client =
        std::os::unix::net::UnixStream::connect(format!("/proc/self/fd/{}", pinned.as_raw_fd()))
            .unwrap();
    original.set_nonblocking(true).unwrap();
    assert!(original.accept().is_ok());
    assert!(replacement.accept().is_err());
    drop(client);
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(path::pin(&path, peer).is_err());
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = directory.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(path::pin(&link, peer).is_err());
    let temp = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(temp.path().join("socket")).unwrap();
    assert!(path::pin(listener.local_addr().unwrap().as_pathname().unwrap(), peer).is_err());
}

#[test]
fn rejected_descriptor_frames_close_every_received_capability() {
    use std::{
        io::Read,
        os::{fd::IntoRawFd, unix::net::UnixStream},
    };
    for (bytes, count) in [
        (b"ok".to_vec(), 2usize),
        (vec![0; channel::MAX + 1], 1),
        (b"ok".to_vec(), 96),
    ] {
        let (sender, receiver) = UnixDatagram::pair().unwrap();
        let (passed, mut observer) = UnixStream::pair().unwrap();
        observer
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        let mut iov = libc::iovec {
            iov_base: bytes.as_ptr() as *mut _,
            iov_len: bytes.len(),
        };
        let mut control = [0usize; 128];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen =
            unsafe { libc::CMSG_SPACE((size_of::<i32>() * count) as u32) } as usize;
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&msg);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN((size_of::<i32>() * count) as u32) as usize;
            for index in 0..count {
                std::ptr::write(
                    libc::CMSG_DATA(header).cast::<i32>().add(index),
                    passed.as_raw_fd(),
                );
            }
            assert_eq!(
                libc::sendmsg(sender.as_raw_fd(), &msg, libc::MSG_NOSIGNAL),
                bytes.len() as isize
            );
        }
        drop(passed);
        assert!(channel::receive(&receiver).is_err());
        assert_eq!(observer.read(&mut [0]).unwrap(), 0);
    }
    let file = std::fs::File::open("/dev/null").unwrap();
    let wrong = unsafe { <UnixStream as std::os::fd::FromRawFd>::from_raw_fd(file.into_raw_fd()) };
    assert!(connect::ensure_stream(&wrong).is_err());
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0);
    let unconnected = unsafe { <UnixStream as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    assert!(connect::ensure_stream(&unconnected).is_err());
}

#[tokio::test]
async fn queued_cancellation_does_not_launch_or_retain_a_permit() {
    let held = connect::CONNECTORS.acquire_many(32).await.unwrap();
    let grant = Grant {
        name: "test".into(),
        path: "/run/absent-test".into(),
        owners: vec!["11111111-1111-4111-8111-111111111111".into()],
        uid: 1000,
        gid: 1000,
        peer_uid: Some(0),
    };
    let resolved = authorize(
        std::slice::from_ref(&grant),
        &ReservedPeers::default(),
        &grant.owners[0],
        &grant.name,
    )
    .unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let (result, _) = tokio::join!(connect(&resolved, &cancel), async {
        tokio::task::yield_now().await;
        cancel.cancel();
    });
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(connect::CONNECTORS.available_permits(), 0);
    drop(held);
    assert_eq!(connect::CONNECTORS.available_permits(), 32);
}

mod decide;
