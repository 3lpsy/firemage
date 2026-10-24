use super::*;

#[test]
fn timeout_cache_only_tracks_successful_setters_and_clears_removed_deadlines() {
    struct Counter(std::cell::RefCell<Vec<Option<Duration>>>);
    fn timeout(counter: &Counter, value: Option<Duration>) -> io::Result<()> {
        counter.0.borrow_mut().push(value);
        Ok(())
    }
    let mut stream = DeadlineIo {
        inner: Counter(Default::default()),
        setter: None,
        timeout: None,
        deadline: Some(Instant::now() + Duration::from_secs(20)),
        context: None,
        failed: false,
        interrupted: None,
    };
    stream.ensure_budget().unwrap();
    assert_eq!(stream.timeout, None);
    stream.setter = Some(timeout);
    stream.ensure_budget().unwrap();
    stream.ensure_budget().unwrap();
    assert_eq!(*stream.inner.0.borrow(), [Some(Duration::from_millis(100))]);
    stream.deadline = Some(Instant::now() + Duration::from_millis(20));
    stream.ensure_budget().unwrap();
    assert!(stream.inner.0.borrow()[1].unwrap() <= Duration::from_millis(20));
    stream.deadline = None;
    stream.ensure_budget().unwrap();
    stream.ensure_budget().unwrap();
    assert_eq!(stream.inner.0.borrow().len(), 3);
    assert_eq!(stream.inner.0.borrow()[2], None);
}
use std::os::unix::net::UnixStream;
#[test]
fn trickled_bytes_cannot_extend_absolute_deadline() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let sender = std::thread::spawn(move || {
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(20));
            if writer.write_all(&[1]).is_err() {
                break;
            }
        }
    });
    let mut stream = DeadlineIo {
        inner: reader,
        setter: Some(UnixStream::set_read_timeout),
        timeout: None,
        deadline: Some(Instant::now() + Duration::from_millis(50)),
        context: None,
        failed: false,
        interrupted: None,
    };
    assert!(stream.read_exact(&mut [0; 8]).is_err());
    drop(stream);
    sender.join().unwrap();
}

#[test]
fn partial_header_and_payload_survive_poll_timeouts_without_duplicate_bytes() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let payload = br#"{"type":"done"}"#;
    let mut wire = vec![0];
    wire.extend(1u64.to_be_bytes());
    wire.extend(7u64.to_be_bytes());
    wire.extend((payload.len() as u32).to_be_bytes());
    wire.extend(payload);
    let sender = std::thread::spawn(move || {
        for chunk in [&wire[..5], &wire[5..23], &wire[23..]] {
            writer.write_all(chunk).unwrap();
            std::thread::sleep(Duration::from_millis(150));
        }
    });
    let mut stream = DeadlineIo {
        inner: reader,
        setter: Some(UnixStream::set_read_timeout),
        timeout: None,
        deadline: Some(Instant::now() + Duration::from_secs(2)),
        context: None,
        failed: false,
        interrupted: None,
    };
    let response: crate::Response =
        crate::frame::receive(&mut stream, 1, 7, crate::MAX_CONTROL).unwrap();
    assert!(matches!(response, crate::Response::Done));
    assert!(!stream.failed);
    sender.join().unwrap();
}

#[test]
fn final_flush_rechecks_context_and_poisoning_before_response_can_pause() {
    struct Flush {
        context: firemage_mount_sync::OperationContext,
        flushed: bool,
    }
    impl Write for Flush {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushed = true;
            self.context.cancel();
            Ok(())
        }
    }
    let context = firemage_mount_sync::OperationContext::active_server(
        &firemage_mount_types::Limits::default(),
    )
    .unwrap();
    let mut stream = DeadlineIo {
        inner: Flush {
            context: context.clone(),
            flushed: false,
        },
        setter: None,
        timeout: None,
        deadline: None,
        context: Some(context.clone()),
        failed: false,
        interrupted: None,
    };
    assert_eq!(
        firemage_mount_sync::work_interruption_kind(&stream.flush().unwrap_err()),
        Some(firemage_mount_sync::WorkInterruption::Canceled)
    );
    assert!(stream.inner.flushed);
    assert!(stream.failed);
    assert!(context.pause().is_err());
}

#[test]
fn zero_transport_write_retains_one_reconnect_cause_on_later_calls() {
    struct Zero;
    impl Write for Zero {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Ok(0)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut stream = DeadlineIo {
        inner: Zero,
        setter: None,
        timeout: None,
        deadline: None,
        context: None,
        failed: false,
        interrupted: None,
    };
    assert_eq!(
        stream.write(&[1]).unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    let original = stream.interrupted.clone().unwrap();
    assert_eq!(original.kind(), io::ErrorKind::WriteZero);
    assert_eq!(
        stream.write(&[1]).unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    assert!(Arc::ptr_eq(&original, stream.interrupted.as_ref().unwrap()));
}
