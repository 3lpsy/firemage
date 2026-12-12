#![allow(unsafe_code)]
use super::*;
use crate::HardwareFence;
use firemage_hardware_bluetooth::{
    BluetoothBroker, BluetoothObjectKind as Kind, BluetoothReply, BluetoothRequest,
};
use firemage_hardware_types::HardwareAccess;
use std::{
    collections::HashMap,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::{Child, Command, Stdio},
    sync::{
        Arc, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zbus::{
    connection::Builder,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

struct Bus {
    child: Child,
    _directory: tempfile::TempDir,
    path: std::path::PathBuf,
}

// Wrap dbus-daemon with a synthetic /etc/passwd when the test UID has no host entry.
fn dbus_daemon_command(
    directory: &std::path::Path,
    binary: &std::ffi::OsStr,
    config: &std::path::Path,
) -> std::io::Result<Command> {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    let config_arg = format!("--config-file={}", config.display());
    let uid_text = uid.to_string();
    let has_passwd = std::fs::read_to_string("/etc/passwd").is_ok_and(|text| {
        text.lines()
            .any(|line| line.split(':').nth(2) == Some(uid_text.as_str()))
    });
    if has_passwd {
        let mut command = Command::new(binary);
        command.args(["--nofork", "--nopidfile", &config_arg]);
        return Ok(command);
    }
    let passwd = directory.join("passwd");
    let group = directory.join("group");
    std::fs::write(
        &passwd,
        format!("root:x:0:0:root:/root:/bin/sh\ntest:x:{uid}:{gid}:test:/:/nonexistent\n"),
    )?;
    std::fs::write(&group, format!("root:x:0:\ntest:x:{gid}:\n"))?;
    let mut command = Command::new("/usr/bin/bwrap");
    command
        .args([
            "--unshare-user",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/tmp",
            "--dev",
            "/dev",
        ])
        .arg("--bind")
        .arg(directory)
        .arg(directory)
        .arg("--ro-bind")
        .arg(&passwd)
        .arg("/etc/passwd")
        .arg("--ro-bind")
        .arg(&group)
        .arg("/etc/group")
        .arg("--")
        .arg(binary)
        .args(["--nofork", "--nopidfile", &config_arg]);
    Ok(command)
}
impl Bus {
    async fn new() -> anyhow::Result<Self> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("bus");
        let uid = unsafe { libc::geteuid() };
        let config = firemage_hardware_bluetooth::private_bus_config(uid.max(1))?
            .replace("/bus/socket", path.to_str().unwrap())
            .replace(
                &format!("policy user=\"{}\"", uid.max(1)),
                &format!("policy user=\"{uid}\""),
            );
        std::fs::write(directory.path().join("config"), config)?;
        let binary = std::env::var_os("FIREMAGE_TEST_DBUS_DAEMON")
            .unwrap_or_else(|| "/usr/bin/dbus-daemon".into());
        let mut child =
            dbus_daemon_command(directory.path(), &binary, &directory.path().join("config"))?
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !path.exists() {
                anyhow::ensure!(child.try_wait()?.is_none(), "test bus failed");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            anyhow::Ok(())
        })
        .await??;
        Ok(Self {
            child,
            _directory: directory,
            path,
        })
    }
    async fn backend(
        &self,
        inventory: Arc<RwLock<BluetoothInventory>>,
    ) -> anyhow::Result<Arc<HostBluetoothBackend>> {
        let stream = tokio::net::UnixStream::connect(&self.path).await?;
        let fd = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        assert!(fd >= 0);
        let shutdown = unsafe { OwnedFd::from_raw_fd(fd) };
        let connection = Builder::unix_stream(stream)
            .method_timeout(Duration::from_secs(2))
            .build()
            .await?;
        let owner = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &("org.bluez",),
            )
            .await?
            .body()
            .deserialize()?;
        Ok(Arc::new(HostBluetoothBackend::new(
            connection,
            owner,
            CancellationToken::new(),
            shutdown,
            inventory,
        )))
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
mod control;

#[derive(Default)]
struct CountBackend(AtomicUsize);
impl BluetoothBackend for CountBackend {
    fn execute<'a>(
        &'a self,
        _authority: Uuid,
        _target: &'a BluetoothTarget,
        _request: BluetoothRequest,
        _fence: &'a HardwareFence,
    ) -> BackendFuture<'a, BluetoothReply> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(BluetoothReply::Bytes(vec![1]))
        })
    }
    fn release(&self, _authority: Uuid) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn renew(&self, _authority: Uuid) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
fn properties(values: Vec<(&str, Value<'_>)>) -> HashMap<String, OwnedValue> {
    values
        .into_iter()
        .map(|(key, value)| (key.into(), value.try_to_owned().unwrap()))
        .collect()
}
fn inventory() -> BluetoothInventory {
    let mut inventory = BluetoothInventory::default();
    inventory.begin(AdapterScope::Only(vec!["12:34:56:78:9A:BC".into()]));
    let mut objects = ManagedObjects::new();
    let mut insert = |path: &str, interface: &str, values| {
        objects.insert(
            OwnedObjectPath::try_from(path.to_owned()).unwrap(),
            HashMap::from([(interface.into(), properties(values))]),
        );
    };
    insert(
        "/adapter",
        "org.bluez.Adapter1",
        vec![("Address", Value::from("12:34:56:78:9A:BC"))],
    );
    for (path, address, paired) in [
        ("/one", "AA:BB:CC:DD:EE:01", true),
        ("/two", "AA:BB:CC:DD:EE:02", false),
    ] {
        insert(
            path,
            "org.bluez.Device1",
            vec![
                (
                    "Adapter",
                    Value::from(OwnedObjectPath::try_from("/adapter").unwrap()),
                ),
                ("Address", Value::from(address)),
                ("AddressType", Value::from("public")),
                ("Paired", Value::from(paired)),
            ],
        );
    }
    insert(
        "/service",
        "org.bluez.GattService1",
        vec![
            (
                "Device",
                Value::from(OwnedObjectPath::try_from("/one").unwrap()),
            ),
            ("UUID", Value::from("0000180f-0000-1000-8000-00805f9b34fb")),
        ],
    );
    insert(
        "/characteristic",
        "org.bluez.GattCharacteristic1",
        vec![
            (
                "Service",
                Value::from(OwnedObjectPath::try_from("/service").unwrap()),
            ),
            ("UUID", Value::from("00002a19-0000-1000-8000-00805f9b34fb")),
            ("NotifyAcquired", Value::from(true)),
        ],
    );
    inventory.replace(objects).unwrap();
    inventory
}
#[tokio::test]
async fn grants_filter_ancestry_profile_and_temporary_recreation() -> anyhow::Result<()> {
    let inventory = Arc::new(RwLock::new(inventory()));
    let backend = Arc::new(CountBackend::default());
    let observations = inventory.read().unwrap().devices();
    let one = observations
        .iter()
        .find(|item| item.path == "/one")
        .unwrap()
        .clone();
    let two = observations
        .iter()
        .find(|item| item.path == "/two")
        .unwrap()
        .clone();
    let make = |observation, access| {
        BluetoothAuthority::new(
            vec![BluetoothGrant {
                device_id: Uuid::new_v4(),
                observation,
                access,
            }],
            inventory.clone(),
            backend.clone(),
        )
        .unwrap()
    };
    let observe = make(one.clone(), HardwareAccess::Observe);
    let control = make(one, HardwareAccess::Device);
    let temporary = make(two, HardwareAccess::Device);
    let BluetoothReply::Objects(objects) = observe.request(BluetoothRequest::Objects).await? else {
        panic!()
    };
    assert_eq!(objects.len(), 2);
    assert!(
        objects
            .iter()
            .all(|object| matches!(object.kind, Kind::Adapter | Kind::Device))
    );
    let BluetoothReply::Objects(objects) = control.request(BluetoothRequest::Objects).await? else {
        panic!()
    };
    assert_eq!(objects.len(), 4);
    let characteristic = objects
        .iter()
        .find(|object| object.kind == Kind::Characteristic)
        .unwrap();
    assert!(!characteristic.properties.contains_key("NotifyAcquired"));
    assert!(
        observe
            .request(BluetoothRequest::Read {
                object: characteristic.id.clone(),
                offset: 0
            })
            .await
            .is_err()
    );
    assert!(
        temporary
            .request(BluetoothRequest::Read {
                object: characteristic.id.clone(),
                offset: 0
            })
            .await
            .is_err()
    );
    assert_eq!(backend.0.load(Ordering::SeqCst), 0);
    control
        .request(BluetoothRequest::Read {
            object: characteristic.id.clone(),
            offset: 0,
        })
        .await?;
    assert_eq!(backend.0.load(Ordering::SeqCst), 1);
    inventory.write().unwrap().remove("/two");
    assert!(temporary.request(BluetoothRequest::Objects).await.is_err());
    inventory
        .write()
        .unwrap()
        .begin(AdapterScope::Only(vec!["12:34:56:78:9A:BC".into()]));
    assert!(
        control
            .request(BluetoothRequest::Read {
                object: characteristic.id.clone(),
                offset: 0
            })
            .await
            .is_err()
    );
    assert_eq!(backend.0.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn duplicate_advertisements_follow_each_authoritys_filter() -> anyhow::Result<()> {
    use firemage_hardware_bluetooth::{BluetoothEvent, DiscoveryFilter};
    let inventory = Arc::new(RwLock::new(inventory()));
    let observation = inventory
        .read()
        .unwrap()
        .devices()
        .into_iter()
        .find(|device| device.path == "/one")
        .unwrap();
    let authority = BluetoothAuthority::new(
        vec![BluetoothGrant {
            device_id: Uuid::new_v4(),
            observation,
            access: HardwareAccess::Observe,
        }],
        inventory,
        Arc::new(CountBackend::default()),
    )?;
    let mut events = authority.events()?;
    authority.changed()?;
    while events.try_recv().is_ok() {}
    authority.changed_advertisement(Some("/one"))?;
    assert!(events.try_recv().is_err());
    authority.filters.lock().unwrap().insert(
        "/adapter".into(),
        DiscoveryFilter {
            duplicate_data: true,
            ..Default::default()
        },
    );
    authority.changed_advertisement(Some("/two"))?;
    assert!(events.try_recv().is_err());
    authority.changed_advertisement(Some("/one"))?;
    assert!(matches!(
        events.try_recv()?,
        BluetoothEvent::Properties {
            kind: Kind::Device,
            ..
        }
    ));
    assert!(events.try_recv().is_err());
    Ok(())
}
