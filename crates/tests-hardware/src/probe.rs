use crate::bluez::{CHARACTERISTIC_UUID, SERVICE_UUID};
use anyhow::{Context, Result, ensure};
use btleplug::{
    api::{BDAddr, Central, CentralState, Manager as _, Peripheral as _, ScanFilter, WriteType},
    platform::{Manager, Peripheral},
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{sleep, timeout};

async fn peripherals(milliseconds: u64) -> Result<Vec<Peripheral>> {
    let address = std::env::var("DBUS_SYSTEM_BUS_ADDRESS")
        .context("explicit DBUS_SYSTEM_BUS_ADDRESS is required")?;
    ensure!(
        address.starts_with("unix:path=") || address.starts_with("tcp:"),
        "unsupported explicit bus address"
    );
    let manager = Manager::new().await?;
    let adapters = manager.adapters().await?;
    ensure!(!adapters.is_empty(), "no visible adapters");
    let mut devices = Vec::new();
    for adapter in adapters {
        ensure!(
            adapter.adapter_state().await? == CentralState::PoweredOn,
            "fixture adapter is not powered"
        );
        let _events = adapter.events().await?;
        adapter.start_scan(ScanFilter::default()).await?;
        sleep(Duration::from_millis(milliseconds)).await;
        let result = adapter.peripherals().await;
        adapter.stop_scan().await?;
        devices.extend(result?);
    }
    devices.sort_by_key(Peripheral::address);
    Ok(devices)
}

pub async fn scan(milliseconds: u64, expected: Vec<BDAddr>) -> Result<Value> {
    let devices = peripherals(milliseconds).await?;
    let actual: Vec<_> = devices.iter().map(Peripheral::address).collect();
    if !expected.is_empty() {
        let mut expected = expected;
        expected.sort();
        ensure!(
            actual == expected,
            "visible devices do not match exact allowlist: {actual:?}"
        );
    }
    let mut details = Vec::new();
    for device in devices {
        let properties = device
            .properties()
            .await?
            .context("device properties disappeared")?;
        details.push(
            json!({"address": properties.address.to_string(), "id": device.id().to_string(),
            "name": properties.local_name, "rssi": properties.rssi,
            "services": properties.services.iter().map(ToString::to_string).collect::<Vec<_>>() }),
        );
    }
    Ok(
        json!({"client": "btleplug", "version": "0.11.8", "bluez_async": "0.8.2", "devices": details}),
    )
}

async fn selected(address: BDAddr) -> Result<Peripheral> {
    peripherals(100)
        .await?
        .into_iter()
        .find(|device| device.address() == address)
        .context("selected device is not visible")
}

async fn characteristic(device: &Peripheral) -> Result<btleplug::api::Characteristic> {
    device.connect().await?;
    device.discover_services().await?;
    device
        .characteristics()
        .into_iter()
        .find(|value| {
            value.service_uuid.to_string() == SERVICE_UUID
                && value.uuid.to_string() == CHARACTERISTIC_UUID
        })
        .context("fixture characteristic missing from introspection")
}

pub async fn exercise(address: BDAddr, expected: Option<Vec<u8>>, write: Vec<u8>) -> Result<Value> {
    let device = selected(address).await?;
    let characteristic = characteristic(&device).await?;
    let original = device.read(&characteristic).await?;
    if let Some(expected) = expected {
        ensure!(original == expected, "unexpected initial GATT value");
    }
    let mut notifications = device.notifications().await?;
    device.subscribe(&characteristic).await?;
    device
        .write(&characteristic, &write, WriteType::WithResponse)
        .await?;
    let notification = timeout(Duration::from_secs(5), async {
        while let Some(notification) = notifications.next().await {
            if notification.uuid == characteristic.uuid && notification.value == write {
                return Some(notification);
            }
        }
        None
    })
    .await?
    .context("notification stream ended")?;
    ensure!(
        device.read(&characteristic).await? == write,
        "GATT readback mismatch"
    );
    let descriptor = characteristic
        .descriptors
        .iter()
        .next()
        .context("fixture descriptor missing")?;
    let descriptor_value = device.read_descriptor(descriptor).await?;
    ensure!(descriptor_value == [1, 0], "unexpected descriptor value");
    device.unsubscribe(&characteristic).await?;
    device.disconnect().await?;
    Ok(
        json!({"address": address.to_string(), "read": original, "written": write,
        "notification": notification.value, "descriptor": descriptor_value}),
    )
}

pub async fn read(address: BDAddr) -> Result<Value> {
    let device = selected(address).await?;
    let characteristic = characteristic(&device).await?;
    println!(
        "{}",
        json!({"reading": true, "address": address.to_string()})
    );
    let value = device.read(&characteristic).await?;
    device.disconnect().await?;
    Ok(json!({"address": address.to_string(), "value": value}))
}

pub async fn subscribe(address: BDAddr, milliseconds: u64) -> Result<Value> {
    let device = selected(address).await?;
    let characteristic = characteristic(&device).await?;
    let mut stream = device.notifications().await?;
    device.subscribe(&characteristic).await?;
    println!(
        "{}",
        json!({"subscribed": true, "address": address.to_string()})
    );
    let deadline = sleep(Duration::from_millis(milliseconds));
    tokio::pin!(deadline);
    let mut count = 0;
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            value = stream.next() => {
                let value = value.context("notification stream ended")?;
                if value.uuid == characteristic.uuid {
                    count += 1;
                    println!("{}", json!({"notification": value.value}));
                }
            }
        }
    }
    device.unsubscribe(&characteristic).await?;
    device.disconnect().await?;
    Ok(json!({"notifications": count}))
}

pub fn bytes(value: &str) -> Result<Vec<u8>> {
    ensure!(
        value.len() <= 1024 && value.len().is_multiple_of(2),
        "hex value must contain at most 512 complete bytes"
    );
    Ok(hex::decode(value)?)
}
