use anyhow::{Context, Result, ensure};
use firemage_hardware_usbip::{SavedUsbfsDevice, UsbWorkerIdentity};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    transport: Transport,
    pub device: SavedUsbfsDevice,
    pub workers: UsbWorkerIdentity,
}

#[derive(Serialize, Deserialize)]
enum Transport {
    #[serde(rename = "usbfs-v1")]
    Usbfs,
}

impl Journal {
    pub fn new(device: SavedUsbfsDevice, workers: UsbWorkerIdentity) -> Self {
        Self {
            transport: Transport::Usbfs,
            device,
            workers,
        }
    }

    pub fn read(row: &firemage_orm::hardware_usb_leases::Model) -> Result<Self> {
        let value: Self = serde_json::from_str(&row.record)
            .context("incompatible raw USB recovery journal; retain it for host recovery")?;
        value.device.ensure_valid()?;
        value.workers.ensure_valid()?;
        ensure!(
            value.workers.lease.to_string() == row.id
                && value.workers.boot == value.device.key.boot
                && crate::hardware::claims::physical_key(&value.device.key) == row.physical_key,
            "raw USB recovery journal identity does not match its lease"
        );
        Ok(value)
    }
}
