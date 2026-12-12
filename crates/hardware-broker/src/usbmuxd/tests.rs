#![allow(unsafe_code)]
use super::*;
use crate::HardwareFence;
use firemage_hardware_usbmuxd::{UsbmuxdBroker, UsbmuxdReply, UsbmuxdRequest, plist::Value};
use std::{
    os::fd::OwnedFd,
    sync::{
        Arc, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
};

fn attached(id: u32, udid: &str) -> Value {
    Value::dict([
        ("MessageType", Value::String("Attached".into())),
        ("DeviceID", Value::Integer(id.into())),
        (
            "Properties",
            Value::dict([
                ("DeviceID", Value::Integer(id.into())),
                ("ConnectionType", Value::String("USB".into())),
                ("SerialNumber", Value::String(udid.into())),
                ("ProductID", Value::Integer(1)),
            ]),
        ),
    ])
}

#[test]
fn physical_location_is_bounded_host_metadata_and_not_forwarded_to_guests() {
    for location in [u64::from((3u32 << 16) | 5), 0, 3u64 << 16, u64::MAX] {
        let mut event = attached(1, "00008110-0012345678901234");
        if let Value::Dict(event) = &mut event
            && let Some(Value::Dict(properties)) = event.get_mut("Properties")
        {
            properties.insert("LocationID".into(), Value::Integer(location));
        }
        let mut inventory = UsbmuxdInventory::default();
        inventory.begin();
        let result = inventory.apply(&event);
        if location == u64::from((3u32 << 16) | 5) {
            result.unwrap();
            let observation = inventory.devices().remove(0);
            assert_eq!(observation.location_id, Some(location as u32));
            assert!(
                observation
                    .attached(7)
                    .get("Properties")
                    .unwrap()
                    .as_dict()
                    .unwrap()
                    .get("LocationID")
                    .is_none()
            );
        } else {
            assert!(result.is_err());
            assert!(inventory.epoch().is_none());
        }
    }
}
struct Fake {
    calls: AtomicUsize,
}
impl UsbmuxdBackend for Fake {
    fn value<'a>(
        &'a self,
        _observation: Option<&'a UsbmuxdObservation>,
        _request: UsbmuxdRequest,
        fence: &'a HardwareFence,
    ) -> BackendFuture<'a, Value> {
        Box::pin(async move {
            fence.ensure_open()?;
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(Value::dict([(
                "PairRecordData",
                Value::Data(b"private fixture".to_vec()),
            )]))
        })
    }
    fn connect<'a>(
        &'a self,
        _observation: &'a UsbmuxdObservation,
        _port: u16,
        fence: &'a HardwareFence,
    ) -> BackendFuture<'a, UsbmuxdConnection> {
        Box::pin(async move {
            fence.ensure_open()?;
            self.calls.fetch_add(1, Ordering::Relaxed);
            let (stream, mut peer) = std::os::unix::net::UnixStream::pair()?;
            let shutdown = fence.retain(OwnedFd::from(stream.try_clone()?))?;
            stream.set_nonblocking(true)?;
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let mut byte = [0; 1];
                while peer.read_exact(&mut byte).is_ok() {
                    if peer.write_all(&byte).is_err() {
                        break;
                    }
                }
            });
            Ok(UsbmuxdConnection {
                stream: Box::new(tokio::net::UnixStream::from_std(stream)?),
                shutdown,
            })
        })
    }
}

#[tokio::test]
async fn cross_connection_ids_pair_records_and_revocation_are_host_scoped() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let inventory = Arc::new(RwLock::new(UsbmuxdInventory::default()));
    let observations = {
        let mut inv = inventory.write().unwrap();
        inv.begin();
        inv.apply(&attached(1, "00008030-0011223344556677"))
            .unwrap();
        inv.apply(&attached(2, "00008030-0011223344556688"))
            .unwrap();
        inv.devices()
    };
    let backend = Arc::new(Fake {
        calls: AtomicUsize::new(0),
    });
    let grant = UsbmuxdGrant {
        synthetic_id: 71,
        device_id: uuid::Uuid::new_v4(),
        observation: observations[0].clone(),
    };
    let authority =
        Arc::new(UsbmuxdAuthority::new(vec![grant], inventory.clone(), backend.clone()).unwrap());
    let UsbmuxdReply::Value(list) = authority
        .request(UsbmuxdRequest::ListDevices)
        .await
        .unwrap()
    else {
        panic!()
    };
    let Value::Array(devices) = list.get("DeviceList").unwrap() else {
        panic!()
    };
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].get("DeviceID").unwrap().integer().unwrap(), 71);
    assert!(
        authority
            .request(UsbmuxdRequest::Connect {
                device: 2,
                port: 62078
            })
            .await
            .is_err()
    );
    assert!(
        authority
            .request(UsbmuxdRequest::ReadPairRecord {
                udid: observations[1].udid.clone()
            })
            .await
            .is_err()
    );
    assert_eq!(backend.calls.load(Ordering::Relaxed), 0);
    let UsbmuxdReply::Connected(mut stream) = authority
        .request(UsbmuxdRequest::Connect {
            device: 71,
            port: 62078,
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    stream.write_all(b"x").await.unwrap();
    assert_eq!(stream.read_u8().await.unwrap(), b'x');
    inventory
        .write()
        .unwrap()
        .apply(&Value::dict([
            ("MessageType", Value::String("Detached".into())),
            ("DeviceID", Value::Integer(1)),
        ]))
        .unwrap();
    assert!(authority.ensure_current().is_err());
    assert!(stream.read_u8().await.is_err());
    let before = backend.calls.load(Ordering::Relaxed);
    assert!(authority.request(UsbmuxdRequest::ReadBuid).await.is_err());
    assert_eq!(backend.calls.load(Ordering::Relaxed), before);
    inventory
        .write()
        .unwrap()
        .apply(&attached(3, &observations[0].udid))
        .unwrap();
    assert!(
        authority
            .request(UsbmuxdRequest::Connect {
                device: 71,
                port: 62078
            })
            .await
            .is_err()
    );
}

#[test]
fn reused_ids_and_duplicate_udids_fence_observations() {
    let mut inventory = UsbmuxdInventory::default();
    inventory.begin();
    inventory
        .apply(&attached(4, "00008030-0011223344556677"))
        .unwrap();
    inventory
        .apply(&attached(2, "00008030-0011223344556688"))
        .unwrap();
    assert_eq!(inventory.devices().len(), 2);
    inventory
        .apply(&attached(5, "00008030-0011223344556677"))
        .unwrap();
    assert_eq!(inventory.devices().len(), 1);
    inventory
        .apply(&Value::dict([
            ("MessageType", Value::String("Detached".into())),
            ("DeviceID", Value::Integer(4)),
        ]))
        .unwrap();
    assert!(
        inventory
            .apply(&attached(4, "00008030-0011223344556699"))
            .is_err()
    );
    assert!(inventory.devices().is_empty());
    assert!(inventory.epoch().is_none());
}

#[tokio::test]
async fn same_process_socket_replacement_cannot_reuse_old_device_mappings() -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("usbmuxd");
    let old_listener = std::os::unix::net::UnixListener::bind(&path)?;
    let identity = super::socket::SocketIdentity::capture(&path)?;
    let mut client = std::os::unix::net::UnixStream::connect(&path)?;
    let (mut daemon, _) = old_listener.accept()?;
    client.write_all(b"a")?;
    let mut byte = [0];
    daemon.read_exact(&mut byte)?;
    client.set_nonblocking(true)?;
    let client = tokio::net::UnixStream::from_std(client)?;
    let endpoint = firemage_unix_tunnel::HostEndpoint {
        path: path.clone(),
        uid: unsafe { libc::geteuid() }.max(1),
        gid: unsafe { libc::getegid() }.max(1),
        peer_uid: Some(unsafe { libc::geteuid() }),
        reserved: Default::default(),
    };
    let backend = HostUsbmuxdBackend::new(
        endpoint,
        &client,
        identity,
        tokio_util::sync::CancellationToken::new(),
    )?;
    assert!(backend.is_current_endpoint());
    std::fs::remove_file(&path)?;
    let replacement = std::os::unix::net::UnixListener::bind(&path)?;
    replacement.set_nonblocking(true)?;
    assert!(!backend.is_current_endpoint());
    let observation = UsbmuxdObservation {
        id: uuid::Uuid::new_v4(),
        epoch: uuid::Uuid::new_v4(),
        upstream_id: 7,
        udid: "00000000-0000000000000001".into(),
        product_id: 1,
        location_id: None,
    };
    assert!(
        backend
            .connect(&observation, 62078, &HardwareFence::default())
            .await
            .is_err()
    );
    assert!(replacement.accept().is_err());
    daemon.write_all(b"b")?;
    use tokio::io::AsyncReadExt;
    let mut client = client;
    client.read_exact(&mut byte).await?;
    assert_eq!(byte, [b'b']);
    Ok(())
}
