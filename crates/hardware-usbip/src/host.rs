use crate::{DeviceKey, directory::Directory, inventory::UsbInventory};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, os::unix::fs::MetadataExt, path::PathBuf, sync::Mutex};

pub struct UsbHost {
    pub(crate) sysfs: PathBuf,
    pub(crate) boot: uuid::Uuid,
    pub(crate) observations: Mutex<BTreeMap<DeviceKey, uuid::Uuid>>,
    pub(crate) is_fixture: bool,
}

impl UsbHost {
    pub fn open() -> Result<Self> {
        let sysfs = PathBuf::from("/sys");
        Directory::open(&sysfs.join("bus/usb/devices"))?.ensure_sysfs()?;
        let boot = Self::current_boot_id()?;
        Ok(Self {
            sysfs,
            boot,
            observations: Mutex::default(),
            is_fixture: false,
        })
    }

    pub fn current_boot_id() -> Result<uuid::Uuid> {
        let boot: uuid::Uuid = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .parse()?;
        ensure!(!boot.is_nil(), "invalid host boot identity");
        Ok(boot)
    }

    pub fn inventory(&self) -> Result<UsbInventory> {
        crate::inventory::read(self)
    }

    pub(crate) fn pin(&self, bus_id: &str) -> Result<Directory> {
        ensure!(crate::model::is_bus_id(bus_id), "invalid USB bus identity");
        let path = self
            .sysfs
            .join("bus/usb/devices")
            .join(bus_id)
            .canonicalize()?;
        ensure!(
            path.starts_with(self.sysfs.join("devices")),
            "USB device escaped host sysfs"
        );
        let pin = Directory::open(&path)?;
        if !self.is_fixture {
            pin.ensure_sysfs()?;
        }
        Ok(pin)
    }

    pub(crate) fn ensure_pin(&self, key: &DeviceKey) -> Result<Directory> {
        key.ensure_valid()?;
        ensure!(
            key.boot == self.boot,
            "USB observation belongs to another host boot"
        );
        let pin = self.pin(&key.bus_id)?;
        let current = crate::inventory::read_key(self, &pin, &key.bus_id)?;
        ensure!(current == *key, "USB device observation changed");
        let metadata = pin.metadata()?;
        ensure!(
            metadata.ino() == key.inode && metadata.dev() == key.filesystem,
            "USB directory identity changed"
        );
        Ok(pin)
    }

    pub fn ensure_current(&self, key: &DeviceKey) -> Result<()> {
        self.ensure_pin(key).map(|_| ())
    }

    pub fn boot_id(&self) -> uuid::Uuid {
        self.boot
    }

    pub fn observe_layout(
        &self,
        key: &DeviceKey,
    ) -> Result<firemage_usbip_protocol::LayoutObservation> {
        let pin = self.ensure_pin(key)?;
        let layout = crate::layout::read(&pin, &key.bus_id)?;
        self.ensure_current(key)?;
        Ok(layout)
    }

    /// Read kernel-cached endpoint timing and speed from the same pinned connection as its layout.
    pub fn observe_usbfs_layout(
        &self,
        key: &DeviceKey,
    ) -> Result<firemage_usbfs_adapter::UsbfsLayout> {
        let pin = self.ensure_pin(key)?;
        let layout = crate::layout::read_usbfs(&pin, &key.bus_id)?;
        self.ensure_current(key)?;
        Ok(layout)
    }
}
