use super::*;
use std::io::{BufRead, BufReader};

fn observer(stream: UnixStream) -> Observer {
    Observer {
        stream,
        point: "scan-read-replace".into(),
        occurrence: 1,
        observed: AtomicU64::new(0),
        timeout: Duration::from_secs(1),
    }
}

#[test]
fn event_is_bounded_and_preserves_non_utf8_path_bytes() {
    let (client, mut controller) = UnixStream::pair().unwrap();
    controller
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let worker = std::thread::spawn(move || {
        observer(client).exchange("scan-read-replace", 1, Some(&[0xff; 4096]))
    });
    let mut line = String::new();
    BufReader::new(&controller).read_line(&mut line).unwrap();
    assert!(line.len() < 3072);
    let event: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(event["point"], "scan-read-replace");
    assert_eq!(event["pid"], std::process::id());
    assert_eq!(event["occurrence"], 1);
    assert_eq!(event["path_hex"], "ff".repeat(1024));
    assert_eq!(event["path_truncated"], true);
    controller.write_all(b"C").unwrap();
    worker.join().unwrap().unwrap();
}

#[test]
fn acknowledgment_is_required_and_wait_is_bounded() {
    let (client, mut controller) = UnixStream::pair().unwrap();
    controller.write_all(b"X").unwrap();
    assert!(observer(client).exchange("plan-durable", 1, None).is_err());
    let (client, _controller) = UnixStream::pair().unwrap();
    let mut observer = observer(client);
    observer.timeout = Duration::from_millis(20);
    let error = observer.exchange("plan-durable", 1, None).unwrap_err();
    assert!(matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));
}

#[test]
fn installation_rejects_unknown_point_and_unbounded_waits() {
    for (point, occurrence, timeout) in [
        ("unknown", 1, Duration::from_secs(1)),
        ("plan-durable", 0, Duration::from_secs(1)),
        ("plan-durable", 1_000_001, Duration::from_secs(1)),
        ("plan-durable", 1, Duration::ZERO),
        ("plan-durable", 1, Duration::from_secs(31)),
    ] {
        let (stream, _controller) = UnixStream::pair().unwrap();
        assert!(install(stream, point, occurrence, timeout).is_err());
    }
}
