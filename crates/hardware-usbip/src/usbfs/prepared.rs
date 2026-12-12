#![allow(unsafe_code)]
use super::{SavedUsbfsDevice, UsbfsDevice, UsbfsPort};
use crate::{DeviceKey, UsbHost, directory::Directory};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DescriptorLayout, DeviceSession, MAX_DESCRIPTOR_BYTES};
use std::{fs::File, sync::Arc};

pub struct PreparedUsbfsDevice {
    pub(super) host: Arc<UsbHost>,
    pub(super) saved: SavedUsbfsDevice,
    pub(super) port: Option<UsbfsPort>,
    pub(super) device: Option<UsbfsDevice>,
    pub(super) is_mutated: bool,
    pub(super) resources: Vec<File>,
    pub(super) _lock: crate::UsbRawClaim,
}

impl PreparedUsbfsDevice {
    /// Persist this exact original state and the worker group before acquiring the parent port.
    pub fn saved(&self) -> &SavedUsbfsDevice {
        &self.saved
    }
}

impl UsbHost {
    pub fn ensure_usbfs_available(&self) -> Result<()> {
        ensure!(
            unsafe { libc::geteuid() } == 0,
            "raw USB requires a privileged Firemage host process"
        );
        Directory::open(&self.sysfs.join("bus/usb/devices"))?.ensure_sysfs()?;
        let directory = Directory::open(std::path::Path::new("/dev/bus/usb"))?;
        use std::os::unix::fs::MetadataExt;
        let metadata = directory.metadata()?;
        ensure!(
            metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
            "raw USB requires root-controlled /dev/bus/usb"
        );
        Ok(())
    }

    pub fn prepare_usbfs(self: &Arc<Self>, key: &DeviceKey) -> Result<PreparedUsbfsDevice> {
        self.ensure_usbfs_available()?;
        let lock = crate::resources::claim_lock(self, key)?;
        let pin = self.ensure_pin(key)?;
        let layout = DescriptorLayout::parse(&pin.read("descriptors", MAX_DESCRIPTOR_BYTES)?)?;
        ensure!(
            !layout.is_hub(),
            "USB hubs cannot be attached; select their devices individually"
        );
        crate::preflight::ensure_supported(&layout)?;
        let quirks = pin
            .optional_text("quirks")?
            .map(|value| u64::from_str_radix(value.trim_start_matches("0x"), 16))
            .transpose()?
            .unwrap_or(0);
        ensure!(
            quirks & ((1 << 5) | (1 << 15) | (1 << 18)) == 0,
            "USB endpoint layout quirks are unsupported by this transport"
        );
        let observed = self.observe_layout(key)?;
        DeviceSession::new(key.devid(), layout, &observed)?;
        let saved = SavedUsbfsDevice {
            key: key.clone(),
            port: self.usbfs_port(key)?,
            configuration: observed.configuration,
            alternates: observed.alternates,
            bindings: self.bindings(&pin, &key.bus_id)?,
            repair: None,
        };
        saved.ensure_valid()?;
        ensure!(
            saved
                .alternates
                .iter()
                .all(|(interface, alternate)| *alternate == 0
                    || saved
                        .bindings
                        .iter()
                        .any(|binding| binding.interface == Some(*interface)
                            && binding.driver.is_some())),
            "USB host interface has a non-default alternate without a driver; reset its host configuration before attachment"
        );
        let resources = crate::resources::ensure_idle(self, &pin)?;
        self.ensure_current(key)?;
        Ok(PreparedUsbfsDevice {
            host: self.clone(),
            saved,
            port: None,
            device: None,
            is_mutated: false,
            resources,
            _lock: lock,
        })
    }

    /// The caller first fences the journal's exact worker group, including all sandbox descendants.
    pub fn recover_usbfs(self: &Arc<Self>, saved: SavedUsbfsDevice) -> Result<PreparedUsbfsDevice> {
        saved.ensure_valid()?;
        ensure!(
            saved.key.boot == self.boot,
            "saved USBFS lease belongs to an earlier host boot"
        );
        let lock = crate::resources::claim_lock(self, &saved.key)?;
        Ok(PreparedUsbfsDevice {
            host: self.clone(),
            saved,
            port: None,
            device: None,
            is_mutated: true,
            resources: vec![],
            _lock: lock,
        })
    }
}
