use firemage_mount_protocol::{
    LEGACY_VERSION, MAX_CONTROL, RemoteEndpoint, Request, Response, serve,
};
use firemage_mount_sync::{Endpoint, changed};
use firemage_mount_types::{Entry, Limits, Manifest, RelativePath};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};

fn send<T: Serialize>(stream: &mut UnixStream, id: u64, value: &T) {
    let data = serde_json::to_vec(value).unwrap();
    stream.write_all(&[0]).unwrap();
    stream.write_all(&id.to_be_bytes()).unwrap();
    stream.write_all(&7u64.to_be_bytes()).unwrap();
    stream
        .write_all(&(data.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&data).unwrap();
}
fn receive<T: DeserializeOwned>(stream: &mut UnixStream) -> T {
    let mut header = [0; 21];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(header[0], 0);
    let length = u32::from_be_bytes(header[17..].try_into().unwrap()) as usize;
    assert!(length <= MAX_CONTROL);
    let mut data = vec![0; length];
    stream.read_exact(&mut data).unwrap();
    serde_json::from_slice(&data).unwrap()
}
struct Changing;
impl Endpoint for Changing {
    fn scan(&mut self) -> io::Result<Manifest> {
        Err(changed("directory changed during scan"))
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        _: &Entry,
        _: &mut dyn Read,
    ) -> io::Result<Entry> {
        unreachable!()
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        unreachable!()
    }
}

#[test]
fn older_client_receives_its_original_failure_layout_and_conservative_disconnect() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(Changing)),
            |_| Ok(false),
        )
    });
    send(
        &mut client,
        0,
        &Request::Hello {
            ordered_ignores: false,
            version: LEGACY_VERSION,
            epoch: 7,
            attachment_id: "legacy".into(),
            max_frame_bytes: MAX_CONTROL,
        },
    );
    assert!(matches!(
        receive::<Response>(&mut client),
        Response::Hello {
            version: LEGACY_VERSION,
            ..
        }
    ));
    send(&mut client, 1, &Request::Scan);
    let reply: serde_json::Value = receive(&mut client);
    assert_eq!(reply["type"], "error");
    assert!(reply.get("code").is_none());
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn new_client_requires_a_peer_upgrade_before_any_data_operation() {
    let (client, mut server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        let request: Request = receive(&mut server);
        assert!(matches!(request, Request::Hello { .. }));
        send(
            &mut server,
            0,
            &Response::Hello {
                ordered_ignores: false,
                version: LEGACY_VERSION,
                epoch: 7,
                max_frame_bytes: MAX_CONTROL,
                identity: None,
            },
        );
    });
    let error = RemoteEndpoint::connect(client, "current".into(), 7, Limits::default())
        .err()
        .unwrap();
    assert!(firemage_mount_types::is_mount_upgrade_required(&error));
    thread.join().unwrap();
}
