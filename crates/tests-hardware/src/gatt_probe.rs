use crate::{
    bus::{self, Selected},
    hostile::denied,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub async fn gatt_denied(address: &str) -> Result<Value> {
    let connection = bus::connect().await?;
    let objects = bus::objects(&connection).await?;
    let own = Selected::find(&objects, address)?;
    denied(&own.device, "org.bluez.Device1", "Connect", &(), false).await?;
    let options = HashMap::<String, OwnedValue>::new();
    for (path, interface) in [
        (&own.characteristic, "org.bluez.GattCharacteristic1"),
        (&own.descriptor, "org.bluez.GattDescriptor1"),
    ] {
        denied(path, interface, "ReadValue", &(&options,), false).await?;
        denied(
            path,
            interface,
            "WriteValue",
            &(vec![0xdeu8, 0xad], &options),
            false,
        )
        .await?;
        denied(
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            &(interface, "Value"),
            false,
        )
        .await?;
        let values: HashMap<String, OwnedValue> = connection
            .call_method(
                Some("org.bluez"),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(interface,),
            )
            .await?
            .body()
            .deserialize()?;
        ensure!(
            !values.contains_key("Value"),
            "cached GATT value leaked via GetAll"
        );
        ensure!(
            !objects[&OwnedObjectPath::try_from(path.as_str())?][interface].contains_key("Value"),
            "cached GATT value leaked via ObjectManager"
        );
    }
    denied(
        &own.characteristic,
        "org.bluez.GattCharacteristic1",
        "StartNotify",
        &(),
        false,
    )
    .await?;
    denied(&own.device, "org.bluez.Device1", "Disconnect", &(), false).await?;
    Ok(json!({"gatt_denied": true, "cached_values_absent": true}))
}
