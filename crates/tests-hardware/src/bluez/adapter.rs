use super::{lifecycle::add_device, state::*};
use std::collections::HashMap;
use zbus::{
    Connection, ObjectServer, fdo,
    zvariant::{OwnedValue, Value},
};

pub(super) struct Adapter {
    pub state: State,
    pub index: usize,
}

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    async fn start_discovery(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<()> {
        self.state.count(self.index, "StartDiscovery");
        self.state.0.lock().unwrap().discovering[self.index] = true;
        add_device(server, self.state.clone(), self.index)
            .await
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        changed(
            connection,
            &adapter_path(self.index),
            "org.bluez.Adapter1",
            vec![("Discovering", Value::from(true))],
        )
        .await?;
        Ok(())
    }
    async fn stop_discovery(&self, #[zbus(connection)] connection: &Connection) -> fdo::Result<()> {
        self.state.count(self.index, "StopDiscovery");
        self.state.0.lock().unwrap().discovering[self.index] = false;
        changed(
            connection,
            &adapter_path(self.index),
            "org.bluez.Adapter1",
            vec![("Discovering", Value::from(false))],
        )
        .await?;
        Ok(())
    }
    fn set_discovery_filter(&self, filter: HashMap<String, OwnedValue>) -> fdo::Result<()> {
        self.state.count(self.index, "SetDiscoveryFilter");
        if filter.len() > 8 {
            return Err(fdo::Error::InvalidArgs("filter too large".into()));
        }
        Ok(())
    }
    fn get_discovery_filters(&self) -> Vec<&str> {
        vec!["UUIDs", "RSSI", "Pathloss", "Transport", "DuplicateData"]
    }
    fn remove_device(&self, _device: zbus::zvariant::OwnedObjectPath) -> fdo::Result<()> {
        self.state.count(self.index, "RemoveDevice");
        Err(fdo::Error::AccessDenied(
            "fixture forbids removal through BlueZ".into(),
        ))
    }
    #[zbus(property)]
    fn address(&self) -> &str {
        ADAPTERS[self.index]
    }
    #[zbus(property)]
    fn address_type(&self) -> &str {
        "public"
    }
    #[zbus(property)]
    fn name(&self) -> String {
        format!("Fixture adapter {}", self.index + 1)
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        self.name()
    }
    #[zbus(property)]
    fn modalias(&self) -> &str {
        "usb:v0000p0000d0000"
    }
    #[zbus(property)]
    fn powered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn set_powered(&self, powered: bool) -> fdo::Result<()> {
        self.state.count(self.index, "SetPowered");
        if powered {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied("fixture power is fixed".into()))
        }
    }
    #[zbus(property)]
    fn discovering(&self) -> bool {
        self.state.0.lock().unwrap().discovering[self.index]
    }
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> Vec<&str> {
        vec![SERVICE_UUID]
    }
}
