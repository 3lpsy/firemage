use super::{UsbfsPortIdentity, device::ensure_bindings};
use crate::{DeviceKey, DriverBinding};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedUsbfsDevice {
    pub key: DeviceKey,
    pub port: UsbfsPortIdentity,
    pub configuration: u8,
    pub alternates: Vec<(u8, u8)>,
    pub bindings: Vec<DriverBinding>,
    #[serde(default)]
    pub repair: Option<DeviceKey>,
}

impl SavedUsbfsDevice {
    pub fn ensure_valid(&self) -> Result<()> {
        self.key.ensure_valid()?;
        self.port.ensure_valid()?;
        if let Some(repair) = &self.repair {
            repair.ensure_valid()?;
            ensure!(
                repair.boot == self.key.boot
                    && repair.bus_id == self.key.bus_id
                    && repair != &self.key,
                "replacement repair is outside the saved physical port"
            );
        }
        ensure_bindings(&self.bindings)?;
        ensure!(
            self.key.boot == self.port.parent.boot && self.key.bus == self.port.parent.bus,
            "saved USBFS parent belongs to another bus or boot"
        );
        let expected_parent = if let Some((parent, _)) = self.key.bus_id.rsplit_once('.') {
            parent.to_owned()
        } else {
            format!("usb{}", self.key.bus)
        };
        ensure!(
            Path::new(&self.port.parent.path)
                .file_name()
                .and_then(|name| name.to_str())
                == Some(expected_parent.as_str()),
            "saved USBFS parent does not contain this device"
        );
        let (_, ports) = self
            .key
            .bus_id
            .split_once('-')
            .ok_or_else(|| anyhow::anyhow!("invalid saved USB bus identity"))?;
        ensure!(
            ports
                .rsplit_once('.')
                .map_or(ports, |(_, port)| port)
                .parse::<u8>()?
                == self.port.port,
            "saved USBFS parent port changed"
        );
        ensure!(
            self.bindings
                .iter()
                .any(|binding| binding.interface.is_none()
                    && binding.driver.as_deref() == Some("usb")),
            "invalid saved USB device driver"
        );
        let mut alternates = BTreeSet::new();
        for &(interface, _) in &self.alternates {
            ensure!(
                interface < 64 && alternates.insert(interface),
                "invalid saved USB alternate set"
            );
        }
        let interfaces: BTreeSet<_> = self
            .bindings
            .iter()
            .filter_map(|binding| binding.interface)
            .collect();
        ensure!(
            alternates == interfaces && (self.configuration != 0 || alternates.is_empty()),
            "saved USB configuration, interfaces and alternates disagree"
        );
        Ok(())
    }
}
