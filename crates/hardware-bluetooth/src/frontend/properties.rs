use crate::{
    BluetoothBroker, BluetoothObject, BluetoothObjectKind, BluetoothReply, BluetoothRequest,
    BluetoothValue,
};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use zbus::{Connection, Message, zvariant::OwnedValue};

pub(super) fn values(
    values: &BTreeMap<String, BluetoothValue>,
) -> Result<HashMap<String, OwnedValue>> {
    values
        .iter()
        .map(|(name, value)| Ok((name.clone(), value.owned()?)))
        .collect()
}

pub(super) async fn dispatch(
    connection: &Connection,
    message: &Message,
    object: &BluetoothObject,
    broker: &Arc<dyn BluetoothBroker>,
    member: &str,
) -> Result<()> {
    let header = message.header();
    match member {
        "GetAll" => {
            let (name,): (String,) = message.body().deserialize()?;
            ensure!(
                name == object.kind.interface(),
                "Bluetooth interface unavailable"
            );
            connection
                .reply(&header, &values(&object.properties)?)
                .await?;
        }
        "Get" => {
            let (name, key): (String, String) = message.body().deserialize()?;
            ensure!(
                name == object.kind.interface(),
                "Bluetooth interface unavailable"
            );
            connection
                .reply(
                    &header,
                    &object
                        .properties
                        .get(&key)
                        .ok_or_else(|| anyhow::anyhow!("Bluetooth property unavailable"))?
                        .owned()?,
                )
                .await?;
        }
        "Set" => {
            let (name, key, value): (String, String, OwnedValue) = message.body().deserialize()?;
            ensure!(
                object.kind == BluetoothObjectKind::Adapter
                    && name == "org.bluez.Adapter1"
                    && key == "Powered"
                    && bool::try_from(value)?,
                "Bluetooth property mutation denied"
            );
            let BluetoothReply::Objects(graph) = broker.request(BluetoothRequest::Objects).await?
            else {
                anyhow::bail!("Bluetooth graph unavailable");
            };
            ensure!(
                graph.iter().any(|current| current.id == object.id
                    && current.kind == BluetoothObjectKind::Adapter
                    && matches!(
                        current.properties.get("Powered"),
                        Some(BluetoothValue::Boolean(true))
                    )),
                "Bluetooth adapter must already be powered"
            );
            // bluez-async repeats Powered=true before discovery. Acknowledge only an existing state.
            connection.reply(&header, &()).await?;
        }
        _ => anyhow::bail!("Bluetooth property mutation denied"),
    }
    Ok(())
}
