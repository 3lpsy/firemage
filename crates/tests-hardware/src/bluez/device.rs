use super::state::*;
use zbus::{
    Connection, fdo,
    zvariant::{OwnedObjectPath, Value},
};

pub(super) struct Device {
    pub state: State,
    pub index: usize,
}

#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    async fn connect(&self, #[zbus(connection)] connection: &Connection) -> fdo::Result<()> {
        self.state.count(self.index, "Connect")?;
        self.state.lock()?.connected[self.index] = true;
        changed(
            connection,
            &device_path(self.index),
            "org.bluez.Device1",
            vec![
                ("Connected", Value::from(true)),
                ("ServicesResolved", Value::from(true)),
            ],
        )
        .await?;
        Ok(())
    }
    async fn disconnect(&self, #[zbus(connection)] connection: &Connection) -> fdo::Result<()> {
        self.state.count(self.index, "Disconnect")?;
        self.state.lock()?.connected[self.index] = false;
        changed(
            connection,
            &device_path(self.index),
            "org.bluez.Device1",
            vec![
                ("Connected", Value::from(false)),
                ("ServicesResolved", Value::from(false)),
            ],
        )
        .await?;
        Ok(())
    }
    fn pair(&self) -> fdo::Result<()> {
        self.state.count(self.index, "Pair")?;
        Err(fdo::Error::AccessDenied("fixture forbids pairing".into()))
    }
    #[zbus(property)]
    fn adapter(&self) -> fdo::Result<OwnedObjectPath> {
        path(adapter_path(self.index))
    }
    #[zbus(property)]
    fn address(&self) -> &str {
        ADDRESSES[self.index]
    }
    #[zbus(property)]
    fn address_type(&self) -> &str {
        if self.index == 0 { "public" } else { "random" }
    }
    #[zbus(property)]
    fn name(&self) -> String {
        format!("Fixture sensor {}", self.index + 1)
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        self.name()
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        self.index == 0
    }
    #[zbus(property)]
    fn trusted(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn blocked(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn legacy_pairing(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn connected(&self) -> fdo::Result<bool> {
        Ok(self.state.lock()?.connected[self.index])
    }
    #[zbus(property)]
    fn services_resolved(&self) -> fdo::Result<bool> {
        self.connected()
    }
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> Vec<&str> {
        vec![SERVICE_UUID]
    }
    #[zbus(property, name = "RSSI")]
    fn rssi(&self) -> i16 {
        -35 - self.index as i16
    }
    #[zbus(property)]
    fn tx_power(&self) -> i16 {
        0
    }
}
