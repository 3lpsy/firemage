#![cfg(test)]
#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothReply, BluetoothRequest};
use firemage_hardware_broker::{HardwareFence, bluetooth::*};
use firemage_hardware_usbmuxd::{
    Frame, UsbmuxdBroker, UsbmuxdFuture, UsbmuxdReply, UsbmuxdRequest, plist::Value,
};
use firemage_hardware_worker::{WorkerHandle, spawn_bluetooth, spawn_usbmuxd};
use std::{
    collections::HashMap,
    sync::{
        Arc, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as BusValue};

mod raw_usb;

fn identity() -> (u32, u32) {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    (
        if uid == 0 { 65534 } else { uid },
        if gid == 0 { 65534 } else { gid },
    )
}
struct Echo(AtomicUsize);
impl UsbmuxdBroker for Echo {
    fn request(&self, request: UsbmuxdRequest) -> UsbmuxdFuture<'_> {
        Box::pin(async move {
            match request {
                UsbmuxdRequest::ListDevices => Ok(UsbmuxdReply::Value(Value::dict([(
                    "DeviceList",
                    Value::Array(vec![Value::dict([("DeviceID", Value::Integer(17))])]),
                )]))),
                UsbmuxdRequest::Connect {
                    device: 17,
                    port: 1234,
                } => {
                    self.0.fetch_add(1, Ordering::SeqCst);
                    let (host, mut echo) = tokio::io::duplex(1024);
                    tokio::spawn(async move {
                        let mut bytes = [0; 4];
                        echo.read_exact(&mut bytes).await.unwrap();
                        echo.write_all(&bytes).await.unwrap();
                        let mut end = [0; 1];
                        assert_eq!(echo.read(&mut end).await.unwrap(), 0);
                    });
                    Ok(UsbmuxdReply::Connected(Box::new(host)))
                }
                _ => anyhow::bail!("device unavailable"),
            }
        })
    }
    fn denied(&self) {}
}
async fn guest(
    worker: Arc<WorkerHandle>,
) -> Result<(
    tokio::net::UnixStream,
    tokio::task::JoinHandle<Result<(u64, u64)>>,
)> {
    let (parent, guest) = std::os::unix::net::UnixStream::pair()?;
    guest.set_nonblocking(true)?;
    let task =
        tokio::spawn(async move { worker.serve_unix(parent, CancellationToken::new()).await });
    Ok((tokio::net::UnixStream::from_std(guest)?, task))
}
async fn usbmuxd() -> Result<()> {
    let (uid, gid) = identity();
    let broker = Arc::new(Echo(AtomicUsize::new(0)));
    let worker = Arc::new(
        spawn_usbmuxd(
            uid,
            gid,
            1,
            "test",
            broker.clone(),
            HardwareFence::default(),
        )
        .await?,
    );
    let (mut socket, task) = guest(worker.clone()).await?;
    Frame {
        tag: 1,
        value: UsbmuxdRequest::ListDevices.value(),
    }
    .write(&mut socket)
    .await?;
    let reply = Frame::read(&mut socket, firemage_hardware_usbmuxd::MAX_REPLY).await?;
    ensure!(reply.tag == 1, "usbmuxd tag mismatch");
    Frame {
        tag: 2,
        value: UsbmuxdRequest::Connect {
            device: 17,
            port: 1234,
        }
        .value(),
    }
    .write(&mut socket)
    .await?;
    let reply = Frame::read(&mut socket, firemage_hardware_usbmuxd::MAX_REPLY).await?;
    ensure!(
        reply.value.get("Number")?.integer()? == 0,
        "usbmuxd connect denied"
    );
    socket.write_all(b"ping").await?;
    let mut echo = [0; 4];
    socket.read_exact(&mut echo).await?;
    assert_eq!(&echo, b"ping");
    let (mut malicious, bad_task) = guest(worker.clone()).await?;
    Frame {
        tag: 1,
        value: Value::dict([("MessageType", Value::String("DeletePairRecord".into()))]),
    }
    .write(&mut malicious)
    .await?;
    assert_ne!(
        Frame::read(&mut malicious, firemage_hardware_usbmuxd::MAX_REPLY)
            .await?
            .value
            .get("Number")?
            .integer()?,
        0
    );
    drop(malicious);
    let _ = bad_task.await?;
    assert_eq!(broker.0.load(Ordering::SeqCst), 1);
    let (mut abandoned, abandoned_task) = guest(worker.clone()).await?;
    Frame {
        tag: 1,
        value: UsbmuxdRequest::ListDevices.value(),
    }
    .write(&mut abandoned)
    .await?;
    Frame::read(&mut abandoned, firemage_hardware_usbmuxd::MAX_REPLY).await?;
    abandoned_task.abort();
    let _ = abandoned_task.await;
    let mut end = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), abandoned.read(&mut end)).await??,
        0
    );
    assert!(worker.is_running());
    worker.shutdown().await;
    let mut end = [0; 1];
    assert_eq!(socket.read(&mut end).await?, 0);
    let _ = task.await?;
    assert!(!worker.is_running());
    Ok(())
}
struct Bluetooth;
impl BluetoothBackend for Bluetooth {
    fn execute<'a>(
        &'a self,
        _authority: uuid::Uuid,
        _target: &'a BluetoothTarget,
        _request: BluetoothRequest,
        _fence: &'a HardwareFence,
    ) -> BackendFuture<'a, BluetoothReply> {
        Box::pin(async { Err(firemage_hardware_bluetooth::BluetoothFailure::Busy.into()) })
    }
    fn release(&self, _authority: uuid::Uuid) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn renew(&self, _authority: uuid::Uuid) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
async fn bluetooth() -> Result<()> {
    let (uid, gid) = identity();
    let mut inventory = BluetoothInventory::default();
    inventory.begin(firemage_hardware_broker::bluetooth::AdapterScope::Only(
        vec!["12:34:56:78:9A:BC".into()],
    ));
    let owned = |value: BusValue| value.try_to_owned().unwrap();
    let objects = HashMap::from([
        (
            OwnedObjectPath::try_from("/adapter")?,
            HashMap::from([(
                "org.bluez.Adapter1".into(),
                HashMap::from([("Address".into(), owned(BusValue::from("12:34:56:78:9A:BC")))]),
            )]),
        ),
        (
            OwnedObjectPath::try_from("/device")?,
            HashMap::from([(
                "org.bluez.Device1".into(),
                HashMap::from([
                    (
                        "Adapter".into(),
                        owned(BusValue::from(OwnedObjectPath::try_from("/adapter")?)),
                    ),
                    ("Address".into(), owned(BusValue::from("AA:BB:CC:DD:EE:FF"))),
                    ("AddressType".into(), owned(BusValue::from("public"))),
                    ("Paired".into(), owned(BusValue::from(true))),
                ]),
            )]),
        ),
    ]);
    inventory.replace(objects)?;
    let observation = inventory.devices().remove(0);
    let authority = Arc::new(BluetoothAuthority::new(
        vec![BluetoothGrant {
            device_id: uuid::Uuid::new_v4(),
            observation,
            access: firemage_hardware_types::HardwareAccess::Device,
        }],
        Arc::new(RwLock::new(inventory)),
        Arc::new(Bluetooth),
    )?);
    let worker = Arc::new(spawn_bluetooth(uid, gid, 1, "test", authority).await?);
    let (socket, task) = guest(worker.clone()).await?;
    let client = zbus::connection::Builder::unix_stream(socket)
        .auth_mechanism(zbus::AuthMechanism::Anonymous)
        .method_timeout(Duration::from_secs(3))
        .build()
        .await?;
    let reply = client
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
        reply.body().deserialize()?;
    assert_eq!(objects.len(), 2);
    let device = objects
        .iter()
        .find(|(_, interfaces)| interfaces.contains_key("org.bluez.Device1"))
        .unwrap()
        .0;
    let error = client
        .call_method(
            Some("org.bluez"),
            device,
            Some("org.bluez.Device1"),
            "Connect",
            &(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, zbus::Error::MethodError(name, _, _) if name.as_str() == "org.bluez.Error.InProgress")
    );
    assert!(client.request_name("org.bluez").await.is_err());
    worker.shutdown().await;
    let _ = task.await?;
    assert!(!worker.is_running());
    Ok(())
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--internal-hardware-worker") {
        if let Err(error) = firemage_hardware_worker::run_inherited() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let args = libtest_mimic::Arguments::from_args();
    let trial = |name: &str, bluetooth: bool| {
        libtest_mimic::Trial::test(name, move || {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(async {
                    tokio::time::timeout(Duration::from_secs(30), async {
                        if bluetooth {
                            self::bluetooth().await
                        } else {
                            usbmuxd().await
                        }
                    })
                    .await?
                })
                .map_err(|error: anyhow::Error| error.to_string().into())
        })
    };
    let mut trials = vec![
        trial(
            "usbmuxd_worker_confines_parser_and_revokes_active_host_stream",
            false,
        ),
        trial("bluetooth_worker_uses_private_bus_and_anonymous_edge", true),
    ];
    trials.extend(raw_usb::trials());
    libtest_mimic::run(&args, trials).exit();
}
