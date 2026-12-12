use serde::Serialize;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

pub const ADAPTERS: [&str; 2] = ["02:00:00:00:10:01", "02:00:00:00:10:02"];
pub const ADDRESSES: [&str; 2] = ["AA:BB:CC:DD:EE:01", "AA:BB:CC:DD:EE:02"];
pub const SERVICE_UUID: &str = "0000180f-0000-1000-8000-00805f9b34fb";
pub const CHARACTERISTIC_UUID: &str = "00002a19-0000-1000-8000-00805f9b34fb";

#[derive(Clone, Default)]
pub(super) struct State(pub Arc<Mutex<Data>>);

#[derive(Serialize)]
pub(super) struct Data {
    pub counters: BTreeMap<String, u64>,
    pub visible: [bool; 2],
    pub connected: [bool; 2],
    pub discovering: [bool; 2],
    pub notifying: [bool; 2],
    pub values: [Vec<u8>; 2],
    pub delay_ms: [u64; 2],
    pub epoch: u64,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            counters: BTreeMap::new(),
            visible: [false; 2],
            connected: [false; 2],
            discovering: [false; 2],
            notifying: [false; 2],
            values: [vec![42], vec![43]],
            delay_ms: [0; 2],
            epoch: 1,
        }
    }
}

impl State {
    pub fn lock(&self) -> zbus::fdo::Result<std::sync::MutexGuard<'_, Data>> {
        self.0
            .lock()
            .map_err(|_| zbus::fdo::Error::Failed("fixture state is poisoned".into()))
    }

    pub fn count(&self, device: usize, method: &str) -> zbus::fdo::Result<()> {
        *self
            .lock()?
            .counters
            .entry(format!("{}.{}", device + 1, method))
            .or_default() += 1;
        Ok(())
    }
}

pub(super) fn adapter_path(index: usize) -> String {
    format!("/org/bluez/hci{index}")
}
pub(super) fn device_path(index: usize) -> String {
    format!(
        "{}/dev_{}",
        adapter_path(index),
        ADDRESSES[index].replace(':', "_")
    )
}
pub(super) fn service_path(index: usize) -> String {
    format!("{}/service0001", device_path(index))
}
pub(super) fn characteristic_path(index: usize) -> String {
    format!("{}/char0001", service_path(index))
}
pub(super) fn descriptor_path(index: usize) -> String {
    format!("{}/desc0001", characteristic_path(index))
}
pub(super) fn path(value: String) -> zbus::fdo::Result<zbus::zvariant::OwnedObjectPath> {
    zbus::zvariant::OwnedObjectPath::try_from(value)
        .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
}

pub(super) async fn changed(
    connection: &zbus::Connection,
    path: &str,
    interface: &str,
    changes: Vec<(&str, zbus::zvariant::Value<'_>)>,
) -> zbus::Result<()> {
    let properties: std::collections::HashMap<_, _> = changes.into_iter().collect();
    connection
        .emit_signal(
            None::<&str>,
            path,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(interface, properties, Vec::<String>::new()),
        )
        .await
}
