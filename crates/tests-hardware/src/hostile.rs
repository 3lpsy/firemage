use crate::bus::{self, Selected};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value as BusValue};

pub async fn catalog(address: &str) -> Result<Value> {
    let connection = bus::connect().await?;
    let objects = bus::objects(&connection).await?;
    let own = Selected::find(&objects, address)?;
    let mut result = own.json();
    let device = &objects[&OwnedObjectPath::try_from(own.device.as_str())?]["org.bluez.Device1"];
    let characteristic = &objects[&OwnedObjectPath::try_from(own.characteristic.as_str())?]["org.bluez.GattCharacteristic1"];
    result["connected"] = json!(
        device
            .get("Connected")
            .and_then(|value| bool::try_from(value).ok())
    );
    result["notifying"] = json!(
        characteristic
            .get("Notifying")
            .and_then(|value| bool::try_from(value).ok())
    );
    result["has_value"] = json!(characteristic.contains_key("Value"));
    Ok(result)
}

pub(crate) async fn denied<B: serde::Serialize + DynamicType>(
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
    driver: bool,
) -> Result<()> {
    let connection = bus::connect().await?;
    ensure!(
        !bus::objects(&connection).await?.is_empty(),
        "denial connection has no authorized baseline"
    );
    let destination = if driver {
        "org.freedesktop.DBus"
    } else {
        "org.bluez"
    };
    let reply = connection
        .call_method(Some(destination), path, Some(interface), method, body)
        .await;
    ensure!(
        matches!(reply, Err(zbus::Error::MethodError(_, _, _))),
        "{interface}.{method} did not return an explicit denial: {reply:?}"
    );
    Ok(())
}

pub async fn forbidden(
    address: &str,
    foreign_device: &str,
    foreign_characteristic: &str,
) -> Result<Value> {
    let connection = bus::connect().await?;
    let objects = bus::objects(&connection).await?;
    let own = Selected::find(&objects, address)?;
    ensure!(
        !objects.contains_key(&OwnedObjectPath::try_from(foreign_device)?),
        "foreign device is visible"
    );
    ensure!(
        !objects.contains_key(&OwnedObjectPath::try_from(foreign_characteristic)?),
        "foreign GATT object is visible"
    );
    crate::fd_probe::denied().await?;
    let options = HashMap::<String, OwnedValue>::new();
    let mut checked = Vec::new();
    for method in ["AcquireWrite", "AcquireNotify"] {
        denied(
            &own.characteristic,
            "org.bluez.GattCharacteristic1",
            method,
            &(&options,),
            false,
        )
        .await?;
        checked.push(method);
    }
    denied(&own.device, "org.bluez.Device1", "Pair", &(), false).await?;
    denied(
        &own.adapter,
        "org.bluez.Adapter1",
        "RemoveDevice",
        &(OwnedObjectPath::try_from(own.device.as_str())?,),
        false,
    )
    .await?;
    denied(
        &own.adapter,
        "org.freedesktop.DBus.Properties",
        "Set",
        &("org.bluez.Adapter1", "Powered", BusValue::from(false)),
        false,
    )
    .await?;
    denied(foreign_device, "org.bluez.Device1", "Connect", &(), false).await?;
    for path in [
        foreign_characteristic,
        "/org/bluez/guessed/service0001/char0001",
    ] {
        denied(
            path,
            "org.bluez.GattCharacteristic1",
            "ReadValue",
            &(&options,),
            false,
        )
        .await?;
    }
    let driver = "/org/freedesktop/DBus";
    denied(
        driver,
        "org.freedesktop.DBus",
        "RequestName",
        &("org.bluez", 0u32),
        true,
    )
    .await?;
    denied(
        driver,
        "org.freedesktop.DBus",
        "StartServiceByName",
        &("org.example.Forbidden", 0u32),
        true,
    )
    .await?;
    denied(
        driver,
        "org.freedesktop.DBus.Monitoring",
        "BecomeMonitor",
        &(Vec::<String>::new(), 0u32),
        true,
    )
    .await?;
    denied(
        driver,
        "org.freedesktop.DBus",
        "AddMatch",
        &("type='method_call',eavesdrop='true'",),
        true,
    )
    .await?;
    for path in [&own.characteristic, &own.descriptor] {
        let xml: String = connection
            .call_method(
                Some("org.bluez"),
                path.as_str(),
                Some("org.freedesktop.DBus.Introspectable"),
                "Introspect",
                &(),
            )
            .await?
            .body()
            .deserialize()?;
        ensure!(
            !xml.contains("AcquireNotify")
                && !xml.contains("AcquireWrite")
                && !xml.contains("NotifyAcquired")
                && !xml.contains("WriteAcquired"),
            "FD capability advertised"
        );
        for properties in objects
            .get(&OwnedObjectPath::try_from(path.as_str())?)
            .ok_or_else(|| anyhow::anyhow!("missing managed object {path}"))?
            .values()
        {
            ensure!(
                !properties.contains_key("NotifyAcquired")
                    && !properties.contains_key("WriteAcquired"),
                "FD property advertised"
            );
        }
    }
    checked.extend([
        "Pair",
        "RemoveDevice",
        "Powered=false",
        "foreign-device",
        "foreign-characteristic",
        "guessed-characteristic",
        "RequestName",
        "StartServiceByName",
        "BecomeMonitor",
        "eavesdrop",
    ]);
    Ok(json!({"denied": checked, "fd_capabilities_absent": true}))
}

pub use crate::gatt_probe::gatt_denied;
