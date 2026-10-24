use firemage_mount_protocol::{
    MAX_CONTROL, RemoteEndpoint, Request, Response, VERSION, serve, socket_timeout,
};
use firemage_mount_sync::{Endpoint, FilteredEndpoint};
use firemage_mount_types::{Limits, MountFilter};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

fn pair() -> (UnixStream, UnixStream) {
    let pair = UnixStream::pair().unwrap();
    for stream in [&pair.0, &pair.1] {
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
    }
    pair
}

fn send(stream: &mut UnixStream, value: &impl Serialize) {
    let data = serde_json::to_vec(value).unwrap();
    stream.write_all(&[0]).unwrap();
    stream.write_all(&0u64.to_be_bytes()).unwrap();
    stream.write_all(&7u64.to_be_bytes()).unwrap();
    stream
        .write_all(&(data.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&data).unwrap();
}

fn receive<T: DeserializeOwned>(stream: &mut UnixStream) -> T {
    let mut header = [0; 21];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(
        &header[..17],
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7]
    );
    let size = u32::from_be_bytes(header[17..].try_into().unwrap()) as usize;
    assert!(size <= MAX_CONTROL);
    let mut data = vec![0; size];
    stream.read_exact(&mut data).unwrap();
    serde_json::from_slice(&data).unwrap()
}

fn filter(pattern: &str) -> MountFilter {
    MountFilter {
        ignore: vec!["ios/build".into(), pattern.into()],
        ..Default::default()
    }
}

fn connect(
    stream: UnixStream,
    filters: &MountFilter,
) -> std::io::Result<RemoteEndpoint<UnixStream>> {
    RemoteEndpoint::connect_with_filters(
        stream,
        "project".into(),
        7,
        Limits::default(),
        socket_timeout,
        None,
        filters,
    )
}

#[test]
fn ordinary_v4_hello_shapes_have_no_new_fields() {
    let request = serde_json::to_value(Request::Hello {
        version: VERSION,
        epoch: 7,
        attachment_id: "project".into(),
        max_frame_bytes: MAX_CONTROL,
        ordered_ignores: false,
    })
    .unwrap();
    assert_eq!(
        request,
        serde_json::json!({
            "type":"hello", "version":4, "epoch":7,
            "attachment_id":"project", "max_frame_bytes":MAX_CONTROL,
        })
    );
    let reply = serde_json::to_value(Response::Hello {
        version: VERSION,
        epoch: 7,
        max_frame_bytes: MAX_CONTROL,
        identity: None,
        ordered_ignores: false,
    })
    .unwrap();
    assert_eq!(
        reply,
        serde_json::json!({
            "type":"hello", "version":4, "epoch":7, "max_frame_bytes":MAX_CONTROL,
        })
    );
}

#[test]
fn ordered_client_rejects_missing_ack_without_sending_data() {
    for pattern in ["!ios/build/device-testing.zip", r"\!literal"] {
        let (client, mut peer) = pair();
        let task = std::thread::spawn(move || {
            let request: Request = receive(&mut peer);
            assert!(matches!(
                request,
                Request::Hello {
                    ordered_ignores: true,
                    ..
                }
            ));
            send(
                &mut peer,
                &Response::Hello {
                    version: VERSION,
                    epoch: 7,
                    max_frame_bytes: MAX_CONTROL,
                    identity: None,
                    ordered_ignores: false,
                },
            );
            assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        });
        let error = connect(client, &filter(pattern)).err().unwrap();
        assert!(firemage_mount_types::is_mount_upgrade_required(&error));
        task.join().unwrap();
    }
}

#[test]
fn strict_old_server_rejects_new_marker_before_any_data() {
    #[derive(serde::Deserialize)]
    #[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
    enum OldRequest {
        Hello {
            version: u32,
            epoch: u64,
            attachment_id: String,
            max_frame_bytes: usize,
        },
    }
    let (client, mut peer) = pair();
    let task = std::thread::spawn(move || {
        let value: serde_json::Value = receive(&mut peer);
        assert!(serde_json::from_value::<OldRequest>(value.clone()).is_err());
        let mut plain = value;
        plain.as_object_mut().unwrap().remove("ordered_ignores");
        let OldRequest::Hello {
            version,
            epoch,
            attachment_id,
            max_frame_bytes,
        } = serde_json::from_value(plain).unwrap();
        assert_eq!(
            (version, epoch, attachment_id.as_str(), max_frame_bytes),
            (4, 7, "project", Limits::default().max_frame_bytes)
        );
    });
    let error = connect(client, &filter("!ios/build/device-testing.zip"))
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("ordered mount ignore handshake failed")
    );
    task.join().unwrap();
}

#[test]
fn ordered_endpoint_rejects_markerless_clients_and_preserves_all_files() {
    for filtered in [false, true] {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("ios/build")).unwrap();
        std::fs::write(
            root.path().join("ios/build/device-testing.zip"),
            b"artifact",
        )
        .unwrap();
        let filters = filter("!ios/build/device-testing.zip");
        let endpoint = firemage_mount_fs::FilesystemEndpoint::open(
            root.path(),
            Limits::default(),
            Default::default(),
        )
        .unwrap();
        let endpoint: Box<dyn Endpoint> = if filtered {
            Box::new(
                FilteredEndpoint::with_filters(endpoint, &filters.include, &filters.ignore)
                    .unwrap(),
            )
        } else {
            Box::new(
                endpoint
                    .with_filters(&filters.include, &filters.ignore)
                    .unwrap(),
            )
        };
        assert!(endpoint.is_ordered_ignore_required());
        let (client, peer) = pair();
        let task = std::thread::spawn(move || {
            serve(
                peer,
                Limits::default(),
                |_, _| Ok(endpoint),
                |_| panic!("unnegotiated barrier"),
            )
        });
        assert!(RemoteEndpoint::connect(client, "project".into(), 7, Limits::default()).is_err());
        let error = task.join().unwrap().unwrap_err();
        assert!(firemage_mount_types::is_mount_upgrade_required(&error));
        assert_eq!(
            std::fs::read(root.path().join("ios/build/device-testing.zip")).unwrap(),
            b"artifact"
        );
    }
}

#[test]
fn both_peers_negotiate_before_scanning_exception_contents() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("ios/build")).unwrap();
    std::fs::write(
        root.path().join("ios/build/device-testing.zip"),
        b"artifact",
    )
    .unwrap();
    std::fs::write(root.path().join("ios/build/ignored"), b"private").unwrap();
    let filters = filter("!ios/build/device-testing.zip");
    let endpoint = firemage_mount_fs::FilesystemEndpoint::open(
        root.path(),
        Limits::default(),
        Default::default(),
    )
    .unwrap()
    .with_filters(&filters.include, &filters.ignore)
    .unwrap();
    let (client, peer) = pair();
    let task = std::thread::spawn(move || {
        serve(
            peer,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
        )
    });
    let mut remote = connect(client, &filters).unwrap();
    assert!(remote.is_ordered_ignore_required());
    let manifest = remote.scan().unwrap();
    assert!(manifest.contains_key(
        &firemage_mount_types::RelativePath::new("ios/build/device-testing.zip").unwrap()
    ));
    assert!(
        !manifest
            .contains_key(&firemage_mount_types::RelativePath::new("ios/build/ignored").unwrap())
    );
    drop(remote);
    assert!(task.join().unwrap().is_err());
}
