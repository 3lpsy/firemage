use super::*;

#[test]
fn partial_writes_charge_accepted_transport_bytes_and_local_writes_only_record_work() {
    struct Short;
    impl Write for Short {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len().min(3))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let limiter = RateLimiter::new(1_048_576).unwrap();
    let context = crate::OperationContext::new(&Default::default(), None).unwrap();
    context.set_phase(firemage_mount_types::SyncPhase::Staging);
    limiter.set_operation_context(Some(context.clone()));
    assert_eq!(limiter.writer(Short).write(&[1; 100]).unwrap(), 3);
    let snapshot = context.activity().unwrap();
    assert_eq!(snapshot.metrics.transport_bytes, 3);
    assert_eq!(snapshot.bytes_staged, 3);
    limiter
        .writer(Vec::new())
        .with_throttle(false)
        .write_all(&[2; 100])
        .unwrap();
    assert_eq!(context.activity().unwrap().metrics.transport_bytes, 3);
    assert_eq!(context.activity().unwrap().bytes_staged, 103);
    context.cancel();
    assert!(
        limiter
            .writer(Vec::new())
            .with_throttle(false)
            .write(&[1])
            .is_err()
    );
}

#[test]
fn idle_credit_is_bounded_and_clones_share_reservations() {
    let limiter = RateLimiter::new(65536).unwrap();
    *limiter.next.lock().unwrap() = Instant::now() - Duration::from_secs(3600);
    let first = limiter.reserve(65536).unwrap();
    assert!(first > Duration::from_millis(800));
    let second = limiter.clone().reserve(65536).unwrap();
    assert!(second > Duration::from_millis(1800));
}

#[test]
fn cancellation_after_io_keeps_actual_payload_and_transport_accounting() {
    struct CancelOnWrite(crate::OperationContext);
    impl Write for CancelOnWrite {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.cancel();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let context = crate::OperationContext::new(&Default::default(), None).unwrap();
    context.set_phase(firemage_mount_types::SyncPhase::Staging);
    let limiter = RateLimiter::new(1).unwrap();
    limiter.set_operation_context(Some(context.clone()));
    assert!(
        limiter
            .writer(CancelOnWrite(context.clone()))
            .write_all(b"bytes")
            .is_err()
    );
    let activity = context.activity().unwrap();
    assert_eq!(activity.bytes_staged, 5);
    assert_eq!(activity.metrics.transport_bytes, 5);
    assert_eq!(activity.metrics.throttle_ns, 0);
}
