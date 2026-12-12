use super::*;
use std::{io::Read, os::unix::net::UnixStream};

#[test]
fn poisoned_stream_registry_revokes_existing_sockets() {
    let fence = HardwareFence::default();
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let _retained = fence.retain(stream.into()).unwrap();
    let other = fence.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = other.0.streams.lock().unwrap();
            panic!("interrupt stream registration");
        })
        .join()
        .is_err()
    );
    let (next, _) = UnixStream::pair().unwrap();
    assert!(fence.retain(next.into()).is_err());
    assert!(fence.ensure_open().is_err());
    peer.set_nonblocking(true).unwrap();
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}
