use crate::{batch_test_support::*, frame::*, *};
use firemage_mount_sync::{Endpoint, EndpointErrorKind, endpoint_error_kind};
use firemage_mount_types::Limits;
use std::{io::Read, os::unix::net::UnixStream, time::Duration};

#[test]
fn early_rejection_drains_more_than_socket_capacity_then_preserves_alignment() {
    let (mut remote, thread) = running(true);
    let error = remote
        .apply_batch(&entries(512 * 1024), &mut Input::new(512 * 1024))
        .unwrap_err();
    assert_eq!(
        endpoint_error_kind(&error),
        Some(EndpointErrorKind::Changed)
    );
    assert!(remote.scan().unwrap().is_empty());
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn malformed_payload_and_old_version_batch_requests_close_without_reply_deadlock() {
    for version in [
        LEGACY_VERSION,
        PREVIOUS_VERSION,
        DIAGNOSTIC_VERSION,
        VERSION,
    ] {
        let (mut client, server) = UnixStream::pair().unwrap();
        socket_timeout(&client, Some(Duration::from_secs(3))).unwrap();
        let (finished, completion) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let result = serve_with_timeout(
                server,
                Limits::default(),
                |_, _| Ok(Box::new(TestEndpoint { reject: false })),
                |_| Ok(false),
                socket_timeout,
            );
            finished.send(result.is_err()).unwrap();
            result
        });
        send(
            &mut client,
            0,
            7,
            &Request::Hello {
                ordered_ignores: false,
                version,
                epoch: 7,
                attachment_id: "batch".into(),
                max_frame_bytes: MAX_CONTROL,
            },
            MAX_CONTROL,
        )
        .unwrap();
        assert!(matches!(
            receive::<Response>(&mut client, 0, 7, MAX_CONTROL).unwrap(),
            Response::Hello { .. }
        ));
        send(
            &mut client,
            1,
            7,
            &Request::ApplyBatch {
                entries: entries(4),
            },
            MAX_CONTROL,
        )
        .unwrap();
        if version == VERSION {
            write_frame(&mut client, 1, 8, Frame::Chunk(vec![42; 4]), MAX_CONTROL).unwrap();
        }
        let completed = completion.recv_timeout(Duration::from_secs(2));
        if completed.is_err() {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
        assert!(thread.join().unwrap().is_err());
        assert!(completed.unwrap(), "invalid batch waited for more payload");
        let mut buffer = [0; 1];
        assert!(matches!(client.read(&mut buffer), Ok(0) | Err(_)));
    }
}

#[test]
fn new_client_rejects_all_previous_protocol_versions_before_sending_data() {
    for version in [LEGACY_VERSION, PREVIOUS_VERSION, DIAGNOSTIC_VERSION] {
        let (client, mut server) = UnixStream::pair().unwrap();
        let thread = std::thread::spawn(move || {
            let _: Request = receive(&mut server, 0, 7, MAX_CONTROL).unwrap();
            send(
                &mut server,
                0,
                7,
                &Response::Hello {
                    ordered_ignores: false,
                    version,
                    epoch: 7,
                    max_frame_bytes: MAX_CONTROL,
                    identity: None,
                },
                MAX_CONTROL,
            )
            .unwrap();
            let mut byte = [0];
            assert_eq!(server.read(&mut byte).unwrap(), 0);
        });
        let error = RemoteEndpoint::connect(client, "batch".into(), 7, Limits::default())
            .err()
            .unwrap();
        assert!(firemage_mount_types::is_mount_upgrade_required(&error));
        thread.join().unwrap();
    }
}
