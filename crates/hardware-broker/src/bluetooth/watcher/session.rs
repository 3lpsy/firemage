#![allow(unsafe_code)]
use super::super::{AdapterScope, HostBluetoothBackend, ManagedObjects, transport::Transport};
use super::BluetoothWatcher;
use anyhow::{Result, ensure};
use futures_util::StreamExt;
use std::{sync::Arc, time::Duration};
use zbus::{
    MatchRule, MessageStream, connection::Builder, message::Type, zvariant::OwnedObjectPath,
};
impl BluetoothWatcher {
    fn set_unavailable(&self, reason: &'static str) -> Result<()> {
        *self
            .unavailable
            .write()
            .map_err(|_| anyhow::anyhow!("Bluetooth watcher status unavailable"))? = reason;
        Ok(())
    }

    pub(super) async fn watch(
        &self,
        endpoint: &firemage_unix_tunnel::HostEndpoint,
        scope: &AdapterScope,
    ) -> Result<()> {
        self.set_unavailable(
            "Cannot connect to the Bluetooth bus. Check its socket and configured host identity.",
        )?;
        let stream = firemage_unix_tunnel::connect_endpoint(endpoint, &self.cancel).await?;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let fd = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        ensure!(fd >= 0, "cannot retain Bluetooth backend transport");
        let shutdown = Transport(unsafe { OwnedFd::from_raw_fd(fd) });
        self.set_unavailable("Bluetooth bus authentication is unavailable. The host identity must have a system account and bus access.")?;
        let connection = tokio::time::timeout(
            Duration::from_secs(10),
            Builder::unix_stream(stream)
                .user_id(endpoint.uid)
                .auth_mechanism(zbus::AuthMechanism::External)
                .max_queued(256)
                .method_timeout(Duration::from_secs(10))
                .build(),
        )
        .await??;
        self.set_unavailable("BlueZ is unavailable on the configured Bluetooth bus.")?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &("org.bluez",),
            )
            .await?;
        let owner: String = reply.body().deserialize()?;
        zbus::names::UniqueName::try_from(owner.as_str())?;
        self.set_unavailable(
            "Cannot subscribe to Bluetooth bus changes. Check the host bus policy.",
        )?;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(owner.as_str())?
            .build();
        let mut signals = MessageStream::for_match_rule(rule, &connection, Some(256)).await?;
        let owner_rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")?
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg(0, "org.bluez")?
            .build();
        let mut owners = MessageStream::for_match_rule(owner_rule, &connection, Some(4)).await?;
        let backend = Arc::new(HostBluetoothBackend::new(
            connection,
            owner,
            self.cancel.child_token(),
            shutdown.0.try_clone()?,
            self.inventory.clone(),
        ));
        self.inventory
            .write()
            .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
            .begin(scope.clone());
        self.set_unavailable(
            "Cannot read the BlueZ inventory. Check the host bus policy and daemon.",
        )?;
        self.refresh(&backend).await?;
        *self
            .backend
            .write()
            .map_err(|_| anyhow::anyhow!("Bluetooth backend unavailable"))? = Some(backend.clone());
        self.set_unavailable("The Bluetooth bus connection ended. Firemage is reconnecting.")?;
        self.notify();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let result = loop {
            tokio::select! {biased;
                _=self.cancel.cancelled()=>break Ok(()),
                message=owners.next()=>{let _=message; break Err(anyhow::anyhow!("Bluetooth daemon owner changed"));},
                message=signals.next()=>{
                    let Some(message)=message else{break Err(anyhow::anyhow!("Bluetooth signal connection ended"));};
                    let message=message?;
                    if self.notification(&backend, &message).await? { continue; }
                    if message.header().member().is_some_and(|name|name.as_str()=="InterfacesRemoved") {
                        let (path,_):(OwnedObjectPath,Vec<String>)=message.body().deserialize()?;
                        self.inventory.write().map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?.remove(path.as_str()); backend.retire(); self.notify();
                    }
                    if let Some(path) = disconnected_path(&message)? {
                        self.inventory.write().map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?.disconnect(&path); backend.retire(); self.notify();
                    }
                    let advertisement = advertisement_path(&message)?;
                    self.refresh(&backend).await?; self.notify_advertisement(advertisement.as_deref());
                }
                _=tick.tick()=>{backend.ensure_epoch().await?;backend.expire().await;}
            }
        };
        backend.revoke();
        let _ = backend.connection.clone().close().await;
        result
    }
    async fn refresh(&self, backend: &HostBluetoothBackend) -> Result<()> {
        let objects = self.snapshot(backend).await?;
        self.inventory
            .write()
            .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
            .replace(objects)?;
        backend.retire();
        Ok(())
    }
    pub(super) async fn snapshot(&self, backend: &HostBluetoothBackend) -> Result<ManagedObjects> {
        backend.ensure_epoch().await?;
        let reply = backend
            .connection
            .call_method(
                Some(backend.owner.as_str()),
                "/",
                Some("org.freedesktop.DBus.ObjectManager"),
                "GetManagedObjects",
                &(),
            )
            .await?;
        ensure!(
            reply.data().len() <= 8 * 1024 * 1024 && reply.header().unix_fds().unwrap_or(0) == 0,
            "Bluetooth inventory exceeds limit"
        );
        let objects: ManagedObjects = reply.body().deserialize()?;
        backend.ensure_epoch().await?;
        Ok(objects)
    }
}
fn advertisement_path(message: &zbus::Message) -> Result<Option<String>> {
    if !message
        .header()
        .member()
        .is_some_and(|name| name.as_str() == "PropertiesChanged")
    {
        return Ok(None);
    }
    let (interface, values, _): (
        String,
        std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        Vec<String>,
    ) = message.body().deserialize()?;
    Ok((interface == "org.bluez.Device1"
        && (values.contains_key("ManufacturerData") || values.contains_key("ServiceData")))
    .then(|| message.header().path().map(|path| path.to_string()))
    .flatten())
}

fn disconnected_path(message: &zbus::Message) -> Result<Option<String>> {
    if !message
        .header()
        .member()
        .is_some_and(|name| name.as_str() == "PropertiesChanged")
    {
        return Ok(None);
    }
    let (interface, values, _): (
        String,
        std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        Vec<String>,
    ) = message.body().deserialize()?;
    Ok((interface == "org.bluez.Device1"
        && values
            .get("Connected")
            .is_some_and(|value| bool::try_from(value).is_ok_and(|connected| !connected)))
    .then(|| message.header().path().map(|path| path.to_string()))
    .flatten())
}
