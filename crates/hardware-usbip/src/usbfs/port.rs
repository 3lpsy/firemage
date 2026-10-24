use super::{UsbfsDevice, UsbfsNodeIdentity};
use crate::{DeviceKey, UsbHost, directory::Directory};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbfsPortIdentity {
    pub parent: UsbfsNodeIdentity,
    pub port: u8,
}

impl UsbfsPortIdentity {
    pub fn ensure_valid(&self) -> Result<()> {
        self.parent.ensure_valid()?;
        ensure!(self.port > 0, "invalid USBFS parent port");
        Ok(())
    }
}

impl UsbHost {
    pub fn usbfs_port(&self, key: &DeviceKey) -> Result<UsbfsPortIdentity> {
        let pin = self.ensure_pin(key)?;
        let path = pin.path.parent().context("USB device lacks a parent hub")?;
        let parent = Directory::open(path)?;
        if !self.is_fixture {
            parent.ensure_sysfs()?;
        }
        let port = key
            .bus_id
            .split_once('-')
            .context("invalid USB bus address")?
            .1
            .rsplit('.')
            .next()
            .context("invalid USB port address")?
            .parse()?;
        let saved = UsbfsPortIdentity {
            parent: UsbfsNodeIdentity::capture(self, &parent)?,
            port,
        };
        saved.ensure_valid()?;
        ensure_hub(&parent, port)?;
        self.ensure_current(key)?;
        Ok(saved)
    }
}

/// Only the trusted host retains this file. Closing it releases the hub's auto-probe exclusion.
pub struct UsbfsPort {
    file: Option<UsbfsDevice>,
    identity: UsbfsPortIdentity,
}

impl UsbfsPort {
    pub fn claim(host: &UsbHost, identity: UsbfsPortIdentity) -> Result<Self> {
        identity.ensure_valid()?;
        let parent = identity.parent.pin(host)?;
        ensure_hub(&parent, identity.port)?;
        let file = UsbfsDevice::open(host, &parent, &identity.parent)?;
        file.value(0x80045518, u32::from(identity.port))?;
        identity.parent.pin(host)?;
        Ok(Self {
            file: Some(file),
            identity,
        })
    }

    pub fn release(&mut self) -> Result<()> {
        if let Some(file) = self.file.take() {
            match file.value(0x80045519, u32::from(self.identity.port)) {
                Ok(()) => {}
                Err(error)
                    if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                        matches!(error.raw_os_error(), Some(libc::ENODEV | libc::ENOENT))
                    }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn ensure_hub(pin: &Directory, port: u8) -> Result<()> {
    ensure!(
        pin.number("bDeviceClass", 16)? == 9 && u64::from(port) <= pin.number("maxchild", 10)?,
        "USB parent is not the selected device's hub"
    );
    Ok(())
}
