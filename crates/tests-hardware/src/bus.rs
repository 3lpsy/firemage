use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use zbus::{
    Connection,
    connection::Builder,
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub async fn connect() -> Result<Connection> {
    let address =
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").context("explicit bus address required")?;
    ensure!(
        address.starts_with("unix:path=") || address.starts_with("tcp:"),
        "unsupported bus address"
    );
    let mut builder =
        Builder::address(address.as_str())?.method_timeout(std::time::Duration::from_secs(3));
    if address.starts_with("tcp:") {
        builder = builder.auth_mechanism(zbus::AuthMechanism::Anonymous);
    }
    Ok(builder.build().await?)
}

pub async fn objects(connection: &Connection) -> Result<Objects> {
    Ok(connection
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?
        .body()
        .deserialize()?)
}

pub struct Selected {
    pub adapter: String,
    pub device: String,
    pub characteristic: String,
    pub descriptor: String,
}

impl Selected {
    pub fn find(objects: &Objects, address: &str) -> Result<Self> {
        let (device, properties) = objects
            .iter()
            .find_map(|(path, interfaces)| {
                let properties = interfaces.get("org.bluez.Device1")?;
                (properties
                    .get("Address")
                    .and_then(|v| <&str>::try_from(v).ok())
                    == Some(address))
                .then_some((path.to_string(), properties))
            })
            .context("selected device not visible")?;
        let adapter = OwnedObjectPath::try_from(
            properties
                .get("Adapter")
                .context("missing adapter")?
                .try_clone()?,
        )?
        .to_string();
        let service = child(objects, "org.bluez.GattService1", "Device", &device)?;
        let characteristic = child(
            objects,
            "org.bluez.GattCharacteristic1",
            "Service",
            &service,
        )?;
        let descriptor = child(
            objects,
            "org.bluez.GattDescriptor1",
            "Characteristic",
            &characteristic,
        )?;
        Ok(Self {
            adapter,
            device,
            characteristic,
            descriptor,
        })
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"adapter": self.adapter, "device": self.device,
            "characteristic": self.characteristic, "descriptor": self.descriptor})
    }
}

fn child(objects: &Objects, interface: &str, key: &str, parent: &str) -> Result<String> {
    objects
        .iter()
        .find_map(|(path, interfaces)| {
            let value = interfaces.get(interface)?.get(key)?;
            (OwnedObjectPath::try_from(value.try_clone().ok()?)
                .ok()?
                .as_str()
                == parent)
                .then(|| path.to_string())
        })
        .context("selected GATT child not visible")
}
