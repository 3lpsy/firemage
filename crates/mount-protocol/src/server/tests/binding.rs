use super::super::*;
use std::io::Cursor;

#[derive(Default)]
struct Wire {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}
impl Read for Wire {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.input.read(bytes)
    }
}
impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
struct Empty;
impl Endpoint for Empty {
    fn scan(&mut self) -> io::Result<firemage_mount_types::Manifest> {
        Ok(Default::default())
    }
    fn read(
        &mut self,
        _: &firemage_mount_types::RelativePath,
        _: &firemage_mount_types::Entry,
        _: &mut dyn Write,
    ) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &firemage_mount_types::RelativePath,
        _: Option<&firemage_mount_types::Entry>,
        _: &firemage_mount_types::Entry,
        _: &mut dyn Read,
    ) -> io::Result<firemage_mount_types::Entry> {
        unreachable!()
    }
    fn remove(
        &mut self,
        _: &firemage_mount_types::RelativePath,
        _: &firemage_mount_types::Entry,
    ) -> io::Result<()> {
        unreachable!()
    }
}
fn wire(peer: usize) -> DeadlineIo<Wire> {
    let mut bytes = Vec::new();
    send(
        &mut bytes,
        0,
        7,
        &Request::Hello {
            ordered_ignores: false,
            version: VERSION,
            epoch: 7,
            attachment_id: "mount".into(),
            max_frame_bytes: peer,
        },
        1024 * 1024,
    )
    .unwrap();
    DeadlineIo {
        inner: Wire {
            input: Cursor::new(bytes),
            output: Vec::new(),
        },
        setter: None,
        timeout: None,
        deadline: Some(Instant::now() + Duration::from_secs(30)),
        context: None,
        failed: false,
        interrupted: None,
    }
}
#[test]
fn authorized_limits_preserve_rate_quota_and_negotiate_all_three_frame_caps() {
    for (prebind, peer, selected, expected) in [
        (4096, 8192, 16384, 4096),
        (16384, 4096, 8192, 4096),
        (16384, 8192, 4096, 4096),
    ] {
        let limits = Limits {
            max_bytes_per_second: 64 * 1024,
            max_file_bytes: 64 * 1024 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024 * 1024,
            max_frame_bytes: selected,
            ..Limits::default()
        };
        let mut stream = wire(peer);
        let (_, actual, _, _) = crate::server_handshake::bind(
            &mut stream,
            Limits {
                max_frame_bytes: prebind,
                ..Limits::default()
            },
            |id, epoch| {
                assert_eq!((id, epoch), ("mount", 7));
                Ok((Box::new(Empty), limits.clone()))
            },
        )
        .unwrap();
        assert_eq!(actual.max_frame_bytes, expected);
        assert_eq!(actual.max_bytes_per_second, limits.max_bytes_per_second);
        assert_eq!(actual.max_total_bytes, limits.max_total_bytes);
        let hello: Response = receive(&mut stream.inner.output.as_slice(), 0, 7, expected).unwrap();
        assert!(
            matches!(hello, Response::Hello { max_frame_bytes, .. } if max_frame_bytes == expected)
        );
        let context = request_context(&Request::Scan, &actual, None).unwrap();
        context
            .observe(
                "file",
                firemage_mount_sync::ObservedWork {
                    entries: 1,
                    bytes: 1024 * 1024,
                },
            )
            .unwrap();
        assert!(
            context
                .deadline()
                .unwrap()
                .saturating_duration_since(Instant::now())
                > Duration::from_secs(60)
        );
        assert!(
            context
                .observe(
                    "too-large",
                    firemage_mount_sync::ObservedWork {
                        entries: 1,
                        bytes: actual.max_total_bytes + 1
                    }
                )
                .is_err()
        );
    }
}
#[test]
fn invalid_selected_limits_and_expired_control_frame_produce_no_hello_or_binding() {
    let mut stream = wire(4096);
    let invalid = Limits {
        max_bytes_per_second: 0,
        ..Limits::default()
    };
    assert!(
        crate::server_handshake::bind(&mut stream, Limits::default(), |_, _| Ok((
            Box::new(Empty),
            invalid
        )))
        .is_err()
    );
    assert!(stream.inner.output.is_empty());
    let mut stream = wire(4096);
    stream.deadline = Some(Instant::now());
    assert!(
        crate::server_handshake::bind(&mut stream, Limits::default(), |_, _| {
            panic!("expired header must not bind")
        })
        .is_err()
    );
    assert!(stream.inner.output.is_empty());
}
