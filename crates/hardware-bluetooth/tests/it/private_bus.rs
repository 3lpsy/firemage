#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{
    BluetoothBroker, BluetoothFuture, BluetoothReply, BluetoothRequest,
};
use std::{
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream, UnixStream},
    sync::{mpsc, oneshot},
};
use tokio_util::sync::CancellationToken;
use zbus::{Connection, connection::Builder};

struct Bus {
    process: Child,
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
    async fn start() -> Result<Self> {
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
        let executable = std::env::var_os("FIREMAGE_TEST_DBUS_DAEMON")
            .unwrap_or_else(|| "/usr/bin/dbus-daemon".into());
        let mut process = dbus_daemon_command(
            directory.path(),
            &executable,
            &directory.path().join("config"),
        )?
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !path.exists() {
                ensure!(process.try_wait()?.is_none(), "test private bus failed");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            anyhow::Ok(())
        })
        .await??;
        Ok(Self {
            process,
            _directory: directory,
            path,
        })
    }
    async fn connect(&self, anonymous: bool) -> Result<Connection> {
        let builder = Builder::unix_stream(UnixStream::connect(&self.path).await?).auth_mechanism(
            if anonymous {
                zbus::AuthMechanism::Anonymous
            } else {
                zbus::AuthMechanism::External
            },
        );
        Ok(builder
            .method_timeout(Duration::from_secs(3))
            .build()
            .await?)
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
#[tokio::test]
async fn anonymous_connections_never_acquire_frontend_authority() -> Result<()> {
    let bus = Bus::start().await?;
    let frontend = bus.connect(false).await?;
    frontend.request_name("org.bluez").await?;
    let anonymous = bus.connect(true).await?;
    assert!(anonymous.request_name("org.bluez").await.is_err());
    assert!(
        anonymous
            .request_name("org.example.Eavesdrop")
            .await
            .is_err()
    );
    frontend.close().await?;
    assert!(anonymous.request_name("org.bluez").await.is_err());
    let external = bus.connect(false).await?;
    external.request_name("org.bluez").await?;
    external.close().await?;
    anonymous.close().await?;
    Ok(())
}
struct Fixture(std::sync::atomic::AtomicBool);
impl BluetoothBroker for Fixture {
    fn request(&self, operation: BluetoothRequest) -> BluetoothFuture<'_> {
        Box::pin(async move {
            ensure!(
                matches!(operation, BluetoothRequest::Objects),
                "operation denied"
            );
            Ok(BluetoothReply::Objects(vec![
                firemage_hardware_bluetooth::BluetoothObject {
                    id: "00000000000000000000000000000001".into(),
                    path: "/org/bluez/hci00000000000000000000000000000001".into(),
                    kind: firemage_hardware_bluetooth::BluetoothObjectKind::Adapter,
                    properties: std::collections::BTreeMap::from([(
                        "Powered".into(),
                        firemage_hardware_bluetooth::BluetoothValue::Boolean(
                            self.0.load(std::sync::atomic::Ordering::Relaxed),
                        ),
                    )]),
                },
            ]))
        })
    }
}
#[tokio::test]
async fn real_client_uses_filtered_bus_and_denied_driver_calls_stay_local() -> Result<()> {
    let bus = Bus::start().await?;
    let cancel = CancellationToken::new();
    let (_events, event_receiver) = mpsc::channel(16);
    let (ready, receive) = oneshot::channel();
    let broker = Arc::new(Fixture(std::sync::atomic::AtomicBool::new(true)));
    let frontend = tokio::spawn(firemage_hardware_bluetooth::serve_frontend(
        UnixStream::connect(&bus.path).await?,
        unsafe { libc::geteuid() },
        broker.clone(),
        event_receiver,
        ready,
        cancel.clone(),
    ));
    let name = receive.await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let private = UnixStream::connect(&bus.path).await?;
    let stop = cancel.clone();
    let edge = tokio::spawn(async move {
        let (guest, _) = listener.accept().await?;
        firemage_hardware_bluetooth::serve_edge(guest, private, &name, stop).await
    });
    let guest = Builder::tcp_stream(TcpStream::connect(address).await?)
        .auth_mechanism(zbus::AuthMechanism::Anonymous)
        .method_timeout(Duration::from_secs(3))
        .build()
        .await?;
    let reply = guest
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let objects: std::collections::HashMap<
        zbus::zvariant::OwnedObjectPath,
        std::collections::HashMap<
            String,
            std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        >,
    > = reply.body().deserialize()?;
    assert_eq!(objects.len(), 1);
    let powered = |value| {
        (
            "org.bluez.Adapter1",
            "Powered",
            zbus::zvariant::Value::from(value),
        )
    };
    let path = "/org/bluez/hci00000000000000000000000000000001";
    guest
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &powered(true),
        )
        .await?;
    assert!(
        guest
            .call_method(
                Some("org.bluez"),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &powered(false)
            )
            .await
            .is_err()
    );
    broker.0.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(
        guest
            .call_method(
                Some("org.bluez"),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &powered(true)
            )
            .await
            .is_err()
    );
    assert!(guest.request_name("org.bluez").await.is_err());
    assert!(
        guest
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ListNames",
                &()
            )
            .await
            .is_err()
    );
    assert!(
        guest
            .call_method(
                Some("org.bluez"),
                "/org/bluez/guessed",
                Some("org.bluez.GattCharacteristic1"),
                "AcquireWrite",
                &(std::collections::HashMap::<
                    String,
                    zbus::zvariant::OwnedValue,
                >::new(),)
            )
            .await
            .is_err()
    );
    guest.close().await?;
    cancel.cancel();
    let _ = edge.await?;
    frontend.await??;
    Ok(())
}
