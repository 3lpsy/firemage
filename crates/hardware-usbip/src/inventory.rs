use crate::{DeviceKey, ObservedDevice, UsbHost, directory::Directory};
use anyhow::{Result, ensure};
use firemage_guest_control_protocol::UsbSpeed;
use firemage_usbip_protocol::{DescriptorLayout, MAX_DESCRIPTOR_BYTES};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::MetadataExt,
};

pub struct UsbInventory {
    pub devices: Vec<ObservedDevice>,
    pub errors: Vec<String>,
}

pub(crate) fn read(host: &UsbHost) -> Result<UsbInventory> {
    let directory = Directory::open(&host.sysfs.join("bus/usb/devices"))?;
    let mut result = UsbInventory {
        devices: vec![],
        errors: vec![],
    };
    let mut observations = host
        .observations
        .lock()
        .map_err(|_| anyhow::anyhow!("USB inventory unavailable"))?;
    let mut current = BTreeSet::new();
    for name in directory.entries(2048)? {
        if !crate::model::is_bus_id(&name) {
            continue;
        }
        ensure!(
            result.devices.len() + result.errors.len() < 512,
            "USB inventory exceeds limit"
        );
        match device(host, &name) {
            Ok(mut device) => {
                device.observation = *observations
                    .entry(device.key.clone())
                    .or_insert_with(uuid::Uuid::new_v4);
                current.insert(device.key.clone());
                result.devices.push(device);
            }
            Err(error) => result.errors.push(format!("{name}: {error}")),
        }
    }
    observations.retain(|key, _| current.contains(key));
    let mut identities = BTreeMap::new();
    for device in &result.devices {
        if let Some(serial) = &device.serial {
            *identities
                .entry((
                    device.vendor,
                    device.product,
                    serial.clone(),
                    device.key.descriptor_sha256.clone(),
                ))
                .or_insert(0) += 1;
        }
    }
    for device in &mut result.devices {
        device.is_durable = device.serial.as_ref().is_some_and(|serial| {
            identities[&(
                device.vendor,
                device.product,
                serial.clone(),
                device.key.descriptor_sha256.clone(),
            )] == 1
        });
    }
    Ok(result)
}

fn device(host: &UsbHost, bus_id: &str) -> Result<ObservedDevice> {
    let pin = host.pin(bus_id)?;
    let descriptors = pin.read("descriptors", MAX_DESCRIPTOR_BYTES)?;
    DescriptorLayout::parse(&descriptors)?;
    let key = read_key(host, &pin, bus_id)?;
    ensure!(
        hex::encode(Sha256::digest(&descriptors)) == key.descriptor_sha256,
        "USB descriptors changed during discovery"
    );
    let serial = pin
        .optional_text("serial")?
        .filter(|serial| serial.len() <= 255 && !serial.chars().any(char::is_control));
    let speed = speed(&pin)?;
    let display = |value: Option<String>| {
        value
            .unwrap_or_default()
            .chars()
            .filter(|character| !character.is_control())
            .take(128)
            .collect::<String>()
    };
    let device = ObservedDevice {
        observation: uuid::Uuid::nil(),
        key,
        vendor: u16::try_from(pin.number("idVendor", 16)?)?,
        product: u16::try_from(pin.number("idProduct", 16)?)?,
        serial,
        manufacturer: display(pin.optional_text("manufacturer")?),
        name: display(pin.optional_text("product")?),
        speed,
        physical_port: bus_id.into(),
        descriptors,
        is_durable: false,
    };
    host.ensure_current(&device.key)?;
    Ok(device)
}

pub(crate) fn read_key(host: &UsbHost, pin: &Directory, bus_id: &str) -> Result<DeviceKey> {
    let metadata = pin.metadata()?;
    let key = DeviceKey {
        boot: host.boot,
        bus_id: bus_id.into(),
        bus: u16::try_from(pin.number("busnum", 10)?)?,
        device: u16::try_from(pin.number("devnum", 10)?)?,
        inode: metadata.ino(),
        filesystem: metadata.dev(),
        descriptor_sha256: hex::encode(Sha256::digest(
            pin.read("descriptors", MAX_DESCRIPTOR_BYTES)?,
        )),
        serial: pin
            .optional_text("serial")?
            .filter(|serial| serial.len() <= 255 && !serial.chars().any(char::is_control)),
    };
    key.ensure_valid()?;
    Ok(key)
}

pub(crate) fn speed(pin: &Directory) -> Result<UsbSpeed> {
    Ok(match pin.text("speed")?.as_str() {
        "1.5" => UsbSpeed::Low,
        "12" => UsbSpeed::Full,
        "480" => UsbSpeed::High,
        "5000" => UsbSpeed::Super,
        "10000" | "20000" => UsbSpeed::SuperPlus,
        _ => anyhow::bail!("USB link speed is unsupported"),
    })
}
