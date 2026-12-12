#![allow(unsafe_code)]
use super::*;
use firemage_mount_types::{Limits, SyncPhase};
use std::os::{
    fd::IntoRawFd,
    unix::net::{UnixDatagram, UnixStream},
};

fn pair() -> (Arc<Channel>, UnixDatagram) {
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    (
        Arc::new(Channel::inherit(sender.into_raw_fd()).unwrap()),
        receiver,
    )
}

fn context() -> OperationContext {
    OperationContext::new(
        &Limits::default(),
        Some(Instant::now() + Duration::from_secs(10)),
    )
    .unwrap()
}

fn read(receiver: &UnixDatagram) -> serde_json::Value {
    let mut bytes = [0; MAX_RECORD];
    let count = receiver.recv(&mut bytes).unwrap();
    serde_json::from_slice(&bytes[..count]).unwrap()
}

#[test]
fn validates_connected_datagram_and_prevents_exec_inheritance() {
    let (channel, _) = pair();
    assert_ne!(
        unsafe { libc::fcntl(channel.0.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
        0
    );
    let exported = channel.duplicate_for_endpoint().unwrap();
    assert!(exported.as_raw_fd() >= 5);
    assert_ne!(exported.as_raw_fd(), channel.0.as_raw_fd());
    assert_ne!(
        unsafe { libc::fcntl(exported.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
        0
    );
    let (stream, _) = UnixStream::pair().unwrap();
    assert!(Channel::inherit(stream.as_raw_fd()).is_err());
    let unconnected = UnixDatagram::unbound().unwrap();
    assert!(Channel::inherit(unconnected.as_raw_fd()).is_err());
    assert!(Channel::inherit(2).is_err());
}

#[test]
fn observes_active_context_and_joins_before_terminal_reply() {
    let (channel, receiver) = pair();
    let context = context();
    context.set_phase(SyncPhase::Applying);
    context.plan_operations(42);
    let observer = Observer::start(channel, context.clone(), "request-17", 2).unwrap();
    let initial = read(&receiver);
    assert_eq!(initial["request_id"], "request-17");
    assert_eq!(initial["attachment"], 2);
    assert_eq!(initial["sequence"], 1);
    assert_eq!(initial["activity"]["operations_total"], 42);
    context.complete_operation();
    context.cancel();
    let health = observer.finish();
    assert!(health.error.is_none());
    assert_eq!(health.dropped, 0);
    assert!(health.sent >= 2);
    let mut final_record = initial;
    for sequence in 2..=health.sent {
        final_record = read(&receiver);
        assert_eq!(final_record["sequence"], sequence);
    }
    assert_eq!(final_record["activity"]["operations_completed"], 1);
    receiver.set_nonblocking(true).unwrap();
    assert_eq!(
        receiver.recv(&mut [0; MAX_RECORD]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn full_socket_drops_observations_without_blocking_finish() {
    let (channel, _receiver) = pair();
    let mut full = false;
    for _ in 0..4096 {
        if !channel.send(&[0; MAX_RECORD]).unwrap() {
            full = true;
            break;
        }
    }
    assert!(full);
    // A large datagram may fill byte limits before exhausting room for a small record.
    while channel.send(&[0; 64]).unwrap() {}
    let start = Instant::now();
    let observer = Observer::start(channel, context(), "backpressure", 0).unwrap();
    let health = observer.finish();
    assert!(health.observations >= 2);
    assert_eq!(health.dropped, health.observations);
    assert_eq!(health.sent, 0);
    assert!(health.error.is_none());
    assert!(start.elapsed() < Duration::from_secs(2));
}
