use super::*;
use firemage_hardware_bluetooth::{BluetoothEvent, BluetoothFailure, BluetoothValue, WriteKind};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Default)]
struct Adapter {
    starts: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
    wait: Arc<AtomicBool>,
}
#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    async fn start_discovery(&self) -> zbus::fdo::Result<()> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if self.fail.swap(false, Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed(
                "fixture activation failure".into(),
            ));
        }
        if self.wait.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    fn stop_discovery(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
    fn set_discovery_filter(&self, _filter: HashMap<String, OwnedValue>) {}
}
#[derive(Clone, Default)]
struct Device {
    connected: Arc<AtomicBool>,
    connects: Arc<AtomicUsize>,
    disconnects: Arc<AtomicUsize>,
}
#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    fn connect(&self) {
        self.connects.fetch_add(1, Ordering::SeqCst);
        self.connected.store(true, Ordering::SeqCst);
    }
    fn disconnect(&self) {
        self.disconnects.fetch_add(1, Ordering::SeqCst);
        self.connected.store(false, Ordering::SeqCst);
    }
    #[zbus(property)]
    fn connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }
}
#[derive(Clone, Default)]
struct Characteristic {
    starts: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
    writes: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
    wait: Arc<AtomicBool>,
}
#[zbus::interface(name = "org.bluez.GattCharacteristic1")]
impl Characteristic {
    async fn start_notify(&self) -> zbus::fdo::Result<()> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if self.fail.swap(false, Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed(
                "fixture activation failure".into(),
            ));
        }
        if self.wait.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    fn stop_notify(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
    fn read_value(&self, _options: HashMap<String, OwnedValue>) -> Vec<u8> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        vec![7, 8, 9]
    }
    fn write_value(&self, _value: Vec<u8>, _options: HashMap<String, OwnedValue>) {
        self.writes.fetch_add(1, Ordering::SeqCst);
    }
}
struct Rig {
    bus: Bus,
    server: zbus::Connection,
    backend: Arc<HostBluetoothBackend>,
    inventory: Arc<RwLock<BluetoothInventory>>,
    adapter: Adapter,
    device: Device,
    characteristic: Characteristic,
}
impl Rig {
    async fn new() -> anyhow::Result<Self> {
        let bus = Bus::new().await?;
        let adapter = Adapter::default();
        let device = Device::default();
        let characteristic = Characteristic::default();
        let server = Builder::unix_stream(tokio::net::UnixStream::connect(&bus.path).await?)
            .name("org.bluez")?
            .serve_at("/adapter", adapter.clone())?
            .serve_at("/one", device.clone())?
            .serve_at("/characteristic", characteristic.clone())?
            .build()
            .await?;
        let inventory = Arc::new(RwLock::new(inventory()));
        {
            let mut state = inventory.write().unwrap();
            state
                .objects
                .get_mut("/one")
                .unwrap()
                .properties
                .insert("Connected".into(), BluetoothValue::Boolean(false));
            state
                .objects
                .get_mut("/characteristic")
                .unwrap()
                .properties
                .insert("Value".into(), BluetoothValue::Bytes(vec![99]));
            state
                .objects
                .get_mut("/characteristic")
                .unwrap()
                .properties
                .insert("Notifying".into(), BluetoothValue::Boolean(true));
        }
        let backend = bus.backend(inventory.clone()).await?;
        Ok(Self {
            bus,
            server,
            backend,
            inventory,
            adapter,
            device,
            characteristic,
        })
    }
    fn authority(&self) -> Arc<BluetoothAuthority> {
        let observation = self
            .inventory
            .read()
            .unwrap()
            .devices()
            .into_iter()
            .find(|device| device.path == "/one")
            .unwrap();
        Arc::new(
            BluetoothAuthority::new(
                vec![BluetoothGrant {
                    device_id: Uuid::new_v4(),
                    observation,
                    access: HardwareAccess::Device,
                }],
                self.inventory.clone(),
                self.backend.clone(),
            )
            .unwrap(),
        )
    }
    fn id(&self, path: &str) -> String {
        self.inventory.read().unwrap().objects[path]
            .id
            .simple()
            .to_string()
    }
    fn connection(&self, connected: bool) {
        self.device.connected.store(connected, Ordering::SeqCst);
        {
            let mut inventory = self.inventory.write().unwrap();
            if connected {
                inventory
                    .objects
                    .get_mut("/one")
                    .unwrap()
                    .properties
                    .insert("Connected".into(), BluetoothValue::Boolean(true));
            } else {
                inventory.disconnect("/one");
            }
        }
        self.backend.retire();
    }
    fn connect(&self) -> BluetoothRequest {
        BluetoothRequest::Connect {
            device: self.id("/one"),
        }
    }
    fn read(&self) -> BluetoothRequest {
        BluetoothRequest::Read {
            object: self.id("/characteristic"),
            offset: 0,
        }
    }
    fn write(&self) -> BluetoothRequest {
        BluetoothRequest::Write {
            object: self.id("/characteristic"),
            offset: 0,
            kind: WriteKind::Request,
            value: vec![42],
        }
    }
    fn notify(&self, enabled: bool) -> BluetoothRequest {
        BluetoothRequest::Notify {
            object: self.id("/characteristic"),
            enabled,
        }
    }
    fn scan(&self, enabled: bool) -> BluetoothRequest {
        BluetoothRequest::Discover {
            adapter: self.id("/adapter"),
            enabled,
        }
    }
}
fn busy(error: anyhow::Error) {
    assert_eq!(BluetoothFailure::from_error(&error), BluetoothFailure::Busy);
}
async fn graph(
    authority: &BluetoothAuthority,
) -> anyhow::Result<Vec<firemage_hardware_bluetooth::BluetoothObject>> {
    match authority.request(BluetoothRequest::Objects).await? {
        BluetoothReply::Objects(objects) => Ok(objects),
        _ => panic!("expected objects"),
    }
}
#[tokio::test]
async fn exclusive_gatt_control_filters_cached_values_signals_and_stale_connections()
-> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    let b = rig.authority();
    rig.connection(true);
    for request in [rig.connect(), rig.read(), rig.write(), rig.notify(true)] {
        busy(a.request(request).await.unwrap_err());
    }
    assert_eq!(rig.device.connects.load(Ordering::SeqCst), 0);
    assert_eq!(rig.characteristic.reads.load(Ordering::SeqCst), 0);
    rig.connection(false);
    a.request(rig.connect()).await?;
    for request in [rig.connect(), rig.read(), rig.write(), rig.notify(true)] {
        busy(b.request(request).await.unwrap_err());
    }
    assert_eq!(rig.characteristic.reads.load(Ordering::SeqCst), 0);
    assert_eq!(rig.characteristic.writes.load(Ordering::SeqCst), 0);
    assert_eq!(rig.characteristic.starts.load(Ordering::SeqCst), 0);
    a.request(rig.read()).await?;
    assert!(
        !graph(&a)
            .await?
            .iter()
            .any(|object| object.properties.contains_key("Value"))
    );
    let mut a_events = a.events()?;
    let mut b_events = b.events()?;
    a.changed()?;
    b.changed()?;
    while a_events.try_recv().is_ok() {}
    while b_events.try_recv().is_ok() {}
    a.request(rig.notify(true)).await?;
    b.changed()?;
    assert!(
        !graph(&a)
            .await?
            .iter()
            .any(|object| object.properties.contains_key("Value"))
    );
    assert!(
        !graph(&b)
            .await?
            .iter()
            .any(|object| object.properties.contains_key("Value"))
    );
    rig.inventory
        .write()
        .unwrap()
        .objects
        .get_mut("/characteristic")
        .unwrap()
        .properties
        .insert("Value".into(), BluetoothValue::Bytes(vec![55]));
    let target = BluetoothTarget::resolve(&rig.inventory.read().unwrap(), "/characteristic")?;
    a.notification(&target, &[55])?;
    b.notification(&target, &[55])?;
    let has_value = |event: BluetoothEvent| matches!(event,BluetoothEvent::Properties{values,..}if values.contains_key("Value"));
    let mut a_value = false;
    while let Ok(event) = a_events.try_recv() {
        a_value |= has_value(event);
    }
    assert!(a_value);
    while let Ok(event) = b_events.try_recv() {
        assert!(!has_value(event));
    }
    let reads = rig.characteristic.reads.load(Ordering::SeqCst);
    rig.connection(false);
    a.changed()?;
    assert!(
        !graph(&a)
            .await?
            .iter()
            .any(|object| object.properties.contains_key("Value"))
    );
    rig.connection(true);
    for request in [
        rig.connect(),
        rig.read(),
        rig.write(),
        rig.notify(true),
        BluetoothRequest::Disconnect {
            device: rig.id("/one"),
        },
    ] {
        busy(a.request(request).await.unwrap_err());
    }
    assert_eq!(rig.characteristic.reads.load(Ordering::SeqCst), reads);
    assert_eq!(rig.device.disconnects.load(Ordering::SeqCst), 0);
    assert!(a.is_busy(a.grants[0].device_id));
    Ok(())
}
#[tokio::test]
async fn failed_first_activations_retry_and_reference_counts_stop_only_owned_sessions()
-> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    let b = rig.authority();
    rig.adapter.fail.store(true, Ordering::SeqCst);
    assert!(a.request(rig.scan(true)).await.is_err());
    a.request(rig.scan(true)).await?;
    b.request(rig.scan(true)).await?;
    assert_eq!(rig.adapter.starts.load(Ordering::SeqCst), 2);
    a.request(rig.scan(false)).await?;
    assert_eq!(rig.adapter.stops.load(Ordering::SeqCst), 0);
    b.request(rig.scan(false)).await?;
    assert_eq!(rig.adapter.stops.load(Ordering::SeqCst), 1);
    a.request(rig.connect()).await?;
    rig.characteristic.fail.store(true, Ordering::SeqCst);
    assert!(a.request(rig.notify(true)).await.is_err());
    a.request(rig.notify(true)).await?;
    assert_eq!(rig.characteristic.starts.load(Ordering::SeqCst), 2);
    a.request(rig.notify(false)).await?;
    assert_eq!(rig.characteristic.stops.load(Ordering::SeqCst), 1);
    assert!(!rig.backend.cancel.is_cancelled());
    Ok(())
}
#[tokio::test]
async fn scan_expiry_preserves_control_notifications_and_other_live_scans() -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    let b = rig.authority();
    let other_adapter = Adapter::default();
    rig.server
        .object_server()
        .at("/other_adapter", other_adapter.clone())
        .await?;
    let other_id = Uuid::new_v4();
    rig.inventory.write().unwrap().objects.insert(
        "/other_adapter".into(),
        super::super::inventory::HostObject {
            id: other_id,
            kind: Kind::Adapter,
            connection: Uuid::new_v4(),
            properties: std::collections::BTreeMap::from([(
                "Address".into(),
                BluetoothValue::String("12:34:56:78:9A:BD".into()),
            )]),
        },
    );
    a.request(rig.scan(true)).await?;
    b.request(rig.scan(true)).await?;
    rig.backend
        .discover(a.id, &["/other_adapter".into()])
        .await?;
    a.request(rig.connect()).await?;
    a.request(rig.notify(true)).await?;
    let adapter_id = rig.inventory.read().unwrap().objects["/adapter"].id;
    let expire = |authority| {
        *rig.backend
            .leases
            .lock()
            .unwrap()
            .scans
            .get_mut(&adapter_id)
            .unwrap()
            .owners
            .get_mut(&authority)
            .unwrap() = tokio::time::Instant::now() - Duration::from_secs(1);
    };
    expire(a.id);
    rig.backend.expire().await;
    assert_eq!(rig.adapter.stops.load(Ordering::SeqCst), 0);
    expire(b.id);
    rig.backend.expire().await;
    assert_eq!(rig.adapter.stops.load(Ordering::SeqCst), 1);
    assert_eq!(other_adapter.stops.load(Ordering::SeqCst), 0);
    assert!(
        rig.backend.leases.lock().unwrap().scans[&other_id]
            .owners
            .contains_key(&a.id)
    );
    assert_eq!(rig.characteristic.stops.load(Ordering::SeqCst), 0);
    assert_eq!(rig.device.disconnects.load(Ordering::SeqCst), 0);
    a.request(rig.read()).await?;
    assert!(graph(&a).await?.iter().any(|object| matches!(
        object.properties.get("Notifying"),
        Some(BluetoothValue::Boolean(true))
    )));
    assert!(!a.is_busy(a.grants[0].device_id));
    Ok(())
}

#[tokio::test]
async fn scan_expiry_rechecks_deadlines_after_waiting_for_an_operation() -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let authority = rig.authority();
    authority.request(rig.scan(true)).await?;
    let adapter_id = rig.inventory.read().unwrap().objects["/adapter"].id;
    let operation = rig.backend.operations.lock().await;
    *rig.backend
        .leases
        .lock()
        .unwrap()
        .scans
        .get_mut(&adapter_id)
        .unwrap()
        .owners
        .get_mut(&authority.id)
        .unwrap() = tokio::time::Instant::now() - Duration::from_secs(1);
    let expiry = rig.backend.expire();
    tokio::pin!(expiry);
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut expiry)
            .await
            .is_err()
    );
    *rig.backend
        .leases
        .lock()
        .unwrap()
        .scans
        .get_mut(&adapter_id)
        .unwrap()
        .owners
        .get_mut(&authority.id)
        .unwrap() = tokio::time::Instant::now() + Duration::from_secs(30);
    drop(operation);
    expiry.await;
    assert_eq!(rig.adapter.stops.load(Ordering::SeqCst), 0);
    assert!(
        rig.backend.leases.lock().unwrap().scans[&adapter_id]
            .owners
            .contains_key(&authority.id)
    );
    Ok(())
}

#[tokio::test]
async fn cancelled_activation_fences_unknown_host_outcome_and_fresh_backend_retries()
-> anyhow::Result<()> {
    for notification in [false, true] {
        let rig = Rig::new().await?;
        let a = rig.authority();
        if notification {
            a.request(rig.connect()).await?;
            rig.characteristic.wait.store(true, Ordering::SeqCst);
        } else {
            rig.adapter.wait.store(true, Ordering::SeqCst);
        }
        let operation = if notification {
            rig.notify(true)
        } else {
            rig.scan(true)
        };
        assert!(
            tokio::time::timeout(Duration::from_millis(50), a.request(operation))
                .await
                .is_err()
        );
        assert!(rig.backend.cancel.is_cancelled());
        {
            let leases = rig.backend.leases.lock().unwrap();
            assert!(
                leases.scans.is_empty()
                    && leases.notifications.is_empty()
                    && leases.controls.is_empty()
            );
        }
        rig.adapter.wait.store(false, Ordering::SeqCst);
        rig.characteristic.wait.store(false, Ordering::SeqCst);
        rig.connection(false);
        let backend = rig.bus.backend(rig.inventory.clone()).await?;
        let authority = BluetoothAuthority::new(a.grants.clone(), rig.inventory.clone(), backend)?;
        if notification {
            authority.request(rig.connect()).await?;
            authority.request(rig.notify(true)).await?;
            assert_eq!(rig.characteristic.starts.load(Ordering::SeqCst), 2);
        } else {
            authority.request(rig.scan(true)).await?;
            assert_eq!(rig.adapter.starts.load(Ordering::SeqCst), 2);
        }
    }
    Ok(())
}
#[tokio::test]
async fn removed_objects_and_owner_changes_never_receive_retired_cleanup() -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    a.request(rig.connect()).await?;
    a.request(rig.notify(true)).await?;
    let old = rig
        .inventory
        .write()
        .unwrap()
        .objects
        .remove("/characteristic")
        .unwrap();
    rig.backend.retire();
    rig.inventory.write().unwrap().objects.insert(
        "/characteristic".into(),
        super::super::inventory::HostObject {
            id: Uuid::new_v4(),
            ..old
        },
    );
    a.shutdown().await;
    assert_eq!(rig.characteristic.stops.load(Ordering::SeqCst), 0);
    let b = rig.authority();
    rig.connection(false);
    b.request(rig.connect()).await?;
    b.request(rig.notify(true)).await?;
    rig.server.clone().close().await?;
    let replacement = Builder::unix_stream(tokio::net::UnixStream::connect(&rig.bus.path).await?)
        .name("org.bluez")?
        .serve_at("/characteristic", rig.characteristic.clone())?
        .build()
        .await?;
    b.shutdown().await;
    assert_eq!(rig.characteristic.stops.load(Ordering::SeqCst), 0);
    replacement.close().await?;
    Ok(())
}

#[path = "notifications.rs"]
mod notifications;
