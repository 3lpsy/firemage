use crate::{BluetoothBroker, BluetoothObject, BluetoothReply, BluetoothRequest, WriteKind};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use zbus::{
    Connection, Message,
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub(super) use super::properties::values as properties;
pub(super) fn interfaces(
    object: &BluetoothObject,
) -> Result<HashMap<String, HashMap<String, OwnedValue>>> {
    Ok(HashMap::from([(
        object.kind.interface().into(),
        properties(&object.properties)?,
    )]))
}
pub(super) async fn dispatch(
    connection: &Connection,
    message: &Message,
    objects: &mut BTreeMap<String, BluetoothObject>,
    broker: &Arc<dyn BluetoothBroker>,
) -> Result<()> {
    let header = message.header();
    ensure!(
        header.unix_fds().unwrap_or(0) == 0 && message.data().len() <= 1024 * 1024,
        "Bluetooth message limit exceeded"
    );
    let interface = header
        .interface()
        .ok_or_else(|| anyhow::anyhow!("interface required"))?
        .as_str();
    let member = header
        .member()
        .ok_or_else(|| anyhow::anyhow!("method required"))?
        .as_str();
    let path = header
        .path()
        .ok_or_else(|| anyhow::anyhow!("path required"))?
        .as_str();
    if interface == "org.freedesktop.DBus.ObjectManager"
        && member == "GetManagedObjects"
        && path == "/"
    {
        message.body().deserialize::<()>()?;
        let BluetoothReply::Objects(graph) = broker.request(BluetoothRequest::Objects).await?
        else {
            anyhow::bail!("invalid Bluetooth graph");
        };
        ensure!(
            graph.len() <= 16 * 512 + 16,
            "Bluetooth graph exceeds limit"
        );
        let mut managed = HashMap::new();
        objects.clear();
        for object in graph {
            object.ensure_valid()?;
            managed.insert(
                OwnedObjectPath::try_from(object.path.clone())?,
                interfaces(&object)?,
            );
            objects.insert(object.path.clone(), object);
        }
        connection.reply(&header, &managed).await?;
        return Ok(());
    }
    if interface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        message.body().deserialize::<()>()?;
        connection
            .reply(&header, &super::introspection::xml(path, objects)?)
            .await?;
        return Ok(());
    }
    if interface == "org.freedesktop.DBus.Peer" && member == "Ping" {
        message.body().deserialize::<()>()?;
        connection.reply(&header, &()).await?;
        return Ok(());
    }
    if interface == "org.freedesktop.DBus.Peer" && member == "GetMachineId" {
        message.body().deserialize::<()>()?;
        connection
            .reply(&header, &connection.server_guid().to_string())
            .await?;
        return Ok(());
    }
    let object = objects
        .get(path)
        .ok_or_else(|| anyhow::anyhow!("Bluetooth object unavailable"))?;
    if interface == "org.freedesktop.DBus.Properties" {
        super::properties::dispatch(connection, message, object, broker, member).await?;
        return Ok(());
    }
    ensure!(
        interface == object.kind.interface(),
        "Bluetooth interface unavailable"
    );
    let operation = match (interface, member) {
        ("org.bluez.Adapter1", "GetDiscoveryFilters") => {
            message.body().deserialize::<()>()?;
            connection
                .reply(
                    &header,
                    &vec!["UUIDs", "RSSI", "Pathloss", "Transport", "DuplicateData"],
                )
                .await?;
            return Ok(());
        }
        ("org.bluez.Adapter1", "SetDiscoveryFilter") => {
            let (options,): (HashMap<String, OwnedValue>,) = message.body().deserialize()?;
            let filter = super::filters::discovery_filter(options)?;
            BluetoothRequest::SetDiscoveryFilter {
                adapter: object.id.clone(),
                filter,
            }
        }
        ("org.bluez.Adapter1", "StartDiscovery" | "StopDiscovery") => {
            message.body().deserialize::<()>()?;
            BluetoothRequest::Discover {
                adapter: object.id.clone(),
                enabled: member == "StartDiscovery",
            }
        }
        ("org.bluez.Device1", "Connect" | "Disconnect") => {
            message.body().deserialize::<()>()?;
            if member == "Connect" {
                BluetoothRequest::Connect {
                    device: object.id.clone(),
                }
            } else {
                BluetoothRequest::Disconnect {
                    device: object.id.clone(),
                }
            }
        }
        ("org.bluez.GattCharacteristic1" | "org.bluez.GattDescriptor1", "ReadValue") => {
            let (mut options,): (HashMap<String, OwnedValue>,) = message.body().deserialize()?;
            let offset = options
                .remove("offset")
                .map(u16::try_from)
                .transpose()?
                .unwrap_or(0);
            ensure!(options.is_empty(), "unsupported GATT read options");
            BluetoothRequest::Read {
                object: object.id.clone(),
                offset,
            }
        }
        ("org.bluez.GattCharacteristic1" | "org.bluez.GattDescriptor1", "WriteValue") => {
            let (value, mut options): (Vec<u8>, HashMap<String, OwnedValue>) =
                message.body().deserialize()?;
            ensure!(value.len() <= 65536, "GATT value exceeds limit");
            let offset = options
                .remove("offset")
                .map(u16::try_from)
                .transpose()?
                .unwrap_or(0);
            let kind = match options
                .remove("type")
                .map(String::try_from)
                .transpose()?
                .as_deref()
                .unwrap_or("request")
            {
                "request" => WriteKind::Request,
                "command" => WriteKind::Command,
                "reliable" => WriteKind::Reliable,
                _ => anyhow::bail!("invalid GATT write type"),
            };
            ensure!(options.is_empty(), "unsupported GATT write options");
            BluetoothRequest::Write {
                object: object.id.clone(),
                offset,
                kind,
                value,
            }
        }
        ("org.bluez.GattCharacteristic1", "StartNotify" | "StopNotify") => {
            message.body().deserialize::<()>()?;
            BluetoothRequest::Notify {
                object: object.id.clone(),
                enabled: member == "StartNotify",
            }
        }
        _ => anyhow::bail!("Bluetooth operation denied"),
    };
    match broker.request(operation).await? {
        BluetoothReply::Bytes(value) => {
            ensure!(value.len() <= 65536, "GATT reply exceeds limit");
            connection.reply(&header, &value).await?;
        }
        BluetoothReply::Empty => {
            connection.reply(&header, &()).await?;
        }
        _ => anyhow::bail!("invalid Bluetooth reply"),
    }
    Ok(())
}
