use crate::{BluetoothBroker, BluetoothEvent, BluetoothObject, BluetoothReply, BluetoothRequest};
use anyhow::Result;
use futures_util::StreamExt;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use zbus::{
    Connection, MessageStream, connection::Builder, message::Type, zvariant::OwnedObjectPath,
};

pub async fn serve_frontend(
    socket: tokio::net::UnixStream,
    uid: u32,
    broker: Arc<dyn BluetoothBroker>,
    mut events: mpsc::Receiver<BluetoothEvent>,
    ready: oneshot::Sender<String>,
    cancel: CancellationToken,
) -> Result<()> {
    let connection = Builder::unix_stream(socket)
        .user_id(uid)
        .auth_mechanism(zbus::AuthMechanism::External)
        .max_queued(128)
        .method_timeout(std::time::Duration::from_secs(10))
        .name("org.bluez")?
        .build()
        .await?;
    let mut messages = MessageStream::from(&connection);
    let mut objects = BTreeMap::new();
    if let BluetoothReply::Objects(graph) = broker.request(BluetoothRequest::Objects).await? {
        for object in graph {
            object.ensure_valid()?;
            objects.insert(object.path.clone(), object);
        }
    } else {
        anyhow::bail!("invalid Bluetooth object graph");
    }
    let _ = ready.send(
        connection
            .unique_name()
            .ok_or_else(|| anyhow::anyhow!("private Bluetooth bus has no name"))?
            .to_string(),
    );
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            event = events.recv() => {
                let Some(event) = event else { break; };
                emit(&connection, &mut objects, event).await?;
            }
            message = messages.next() => {
                let Some(message) = message else { break; };
                let message = message?;
                if message.message_type() != Type::MethodCall { continue; }
                let result = super::methods::dispatch(&connection, &message, &mut objects, &broker).await;
                if let Err(error) = result {
                    broker.denied();
                    let failure = crate::BluetoothFailure::from_error(&error);
                    connection.reply_error(&message.header(), failure.dbus_name(), &(failure.to_string(),)).await?;
                }
            }
        }
    }
    connection.close().await?;
    Ok(())
}
async fn emit(
    connection: &Connection,
    objects: &mut BTreeMap<String, BluetoothObject>,
    event: BluetoothEvent,
) -> Result<()> {
    match event {
        BluetoothEvent::Added(object) => {
            object.ensure_valid()?;
            let interfaces = super::methods::interfaces(&object)?;
            connection
                .emit_signal(
                    None::<&str>,
                    "/",
                    "org.freedesktop.DBus.ObjectManager",
                    "InterfacesAdded",
                    &(OwnedObjectPath::try_from(object.path.clone())?, interfaces),
                )
                .await?;
            objects.insert(object.path.clone(), object);
        }
        BluetoothEvent::Removed { path, kind } => {
            objects.remove(&path);
            connection
                .emit_signal(
                    None::<&str>,
                    "/",
                    "org.freedesktop.DBus.ObjectManager",
                    "InterfacesRemoved",
                    &(OwnedObjectPath::try_from(path)?, vec![kind.interface()]),
                )
                .await?;
        }
        BluetoothEvent::Properties {
            path,
            kind,
            values,
            invalidated,
        } => {
            let Some(object) = objects.get_mut(&path) else {
                return Ok(());
            };
            anyhow::ensure!(object.kind == kind, "Bluetooth object kind changed");
            for name in &invalidated {
                object.properties.remove(name);
            }
            object.properties.extend(values.clone());
            object.ensure_valid()?;
            let values = super::methods::properties(&values)?;
            connection
                .emit_signal(
                    None::<&str>,
                    path.as_str(),
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(kind.interface(), values, invalidated),
                )
                .await?;
        }
    }
    Ok(())
}
