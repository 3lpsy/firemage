use super::state::*;
use std::{collections::HashMap, time::Duration};
use zbus::{
    Connection, fdo,
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

pub(super) struct Service {
    pub index: usize,
}
#[zbus::interface(name = "org.bluez.GattService1")]
impl Service {
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        SERVICE_UUID
    }
    #[zbus(property)]
    fn device(&self) -> fdo::Result<OwnedObjectPath> {
        path(device_path(self.index))
    }
    #[zbus(property)]
    fn primary(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn includes(&self) -> Vec<OwnedObjectPath> {
        vec![]
    }
}

pub(super) struct Characteristic {
    pub state: State,
    pub index: usize,
}
#[zbus::interface(name = "org.bluez.GattCharacteristic1")]
impl Characteristic {
    async fn read_value(&self, options: HashMap<String, OwnedValue>) -> fdo::Result<Vec<u8>> {
        self.state.count(self.index, "ReadValue")?;
        let delay = self.state.lock()?.delay_ms[self.index];
        tokio::time::sleep(Duration::from_millis(delay)).await;
        self.state.count(self.index, "ReadCompleted")?;
        let value = self.state.lock()?.values[self.index].clone();
        let offset = offset(&options)?;
        value
            .get(offset..)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| fdo::Error::InvalidArgs("invalid offset".into()))
    }
    async fn write_value(
        &self,
        value: Vec<u8>,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<()> {
        self.state.count(self.index, "WriteValue")?;
        if value.len() > 512 || offset(&options)? != 0 {
            return Err(fdo::Error::InvalidArgs("unsupported fixture write".into()));
        }
        self.state.lock()?.values[self.index] = value.clone();
        if self.state.lock()?.notifying[self.index] {
            changed(
                connection,
                &characteristic_path(self.index),
                "org.bluez.GattCharacteristic1",
                vec![("Value", Value::from(value))],
            )
            .await?;
        }
        Ok(())
    }
    async fn start_notify(&self, #[zbus(connection)] connection: &Connection) -> fdo::Result<()> {
        self.state.count(self.index, "StartNotify")?;
        self.state.lock()?.notifying[self.index] = true;
        changed(
            connection,
            &characteristic_path(self.index),
            "org.bluez.GattCharacteristic1",
            vec![("Notifying", Value::from(true))],
        )
        .await?;
        Ok(())
    }
    async fn stop_notify(&self, #[zbus(connection)] connection: &Connection) -> fdo::Result<()> {
        self.state.count(self.index, "StopNotify")?;
        self.state.lock()?.notifying[self.index] = false;
        changed(
            connection,
            &characteristic_path(self.index),
            "org.bluez.GattCharacteristic1",
            vec![("Notifying", Value::from(false))],
        )
        .await?;
        Ok(())
    }
    fn acquire_notify(&self, _options: HashMap<String, OwnedValue>) -> fdo::Result<(OwnedFd, u16)> {
        self.state.count(self.index, "AcquireNotify")?;
        Err(fdo::Error::AccessDenied(
            "fixture forbids FD acquisition".into(),
        ))
    }
    fn acquire_write(&self, _options: HashMap<String, OwnedValue>) -> fdo::Result<(OwnedFd, u16)> {
        self.state.count(self.index, "AcquireWrite")?;
        Err(fdo::Error::AccessDenied(
            "fixture forbids FD acquisition".into(),
        ))
    }
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        CHARACTERISTIC_UUID
    }
    #[zbus(property)]
    fn service(&self) -> fdo::Result<OwnedObjectPath> {
        path(service_path(self.index))
    }
    #[zbus(property)]
    fn value(&self) -> fdo::Result<Vec<u8>> {
        Ok(self.state.lock()?.values[self.index].clone())
    }
    #[zbus(property)]
    fn notifying(&self) -> fdo::Result<bool> {
        Ok(self.state.lock()?.notifying[self.index])
    }
    #[zbus(property)]
    fn flags(&self) -> Vec<&str> {
        vec!["read", "write", "write-without-response", "notify"]
    }
    #[zbus(property, name = "MTU")]
    fn mtu(&self) -> u16 {
        128
    }
}

pub(super) struct Descriptor {
    pub state: State,
    pub index: usize,
}
#[zbus::interface(name = "org.bluez.GattDescriptor1")]
impl Descriptor {
    fn read_value(&self, _options: HashMap<String, OwnedValue>) -> fdo::Result<Vec<u8>> {
        self.state.count(self.index, "DescriptorReadValue")?;
        Ok(vec![1, 0])
    }
    fn write_value(
        &self,
        _value: Vec<u8>,
        _options: HashMap<String, OwnedValue>,
    ) -> fdo::Result<()> {
        self.state.count(self.index, "DescriptorWriteValue")
    }
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        "00002902-0000-1000-8000-00805f9b34fb"
    }
    #[zbus(property)]
    fn characteristic(&self) -> fdo::Result<OwnedObjectPath> {
        path(characteristic_path(self.index))
    }
    #[zbus(property)]
    fn flags(&self) -> Vec<&str> {
        vec!["read", "write"]
    }
    #[zbus(property)]
    fn value(&self) -> Vec<u8> {
        vec![1, 0]
    }
}

fn offset(options: &HashMap<String, OwnedValue>) -> fdo::Result<usize> {
    options
        .get("offset")
        .map(|value| u16::try_from(value).map(usize::from))
        .transpose()
        .map(|value| value.unwrap_or(0))
        .map_err(|_| fdo::Error::InvalidArgs("invalid offset".into()))
}
