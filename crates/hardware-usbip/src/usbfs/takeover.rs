use super::{PreparedUsbfsDevice, UsbfsPort};
use anyhow::{Context, Result, ensure};
use firemage_usbfs_adapter::UsbfsLayout;
use std::os::fd::OwnedFd;

impl PreparedUsbfsDevice {
    /// The caller holds authorization and a durable journal; each mutation targets an owned device FD.
    pub fn takeover(&mut self) -> Result<UsbfsLayout> {
        ensure!(
            self.port.is_none() && self.device.is_none(),
            "USBFS takeover already started"
        );
        let key = &self.saved.key;
        let pin = self.host.ensure_pin(key)?;
        crate::resources::ensure_still_idle(&self.host, &pin, &self.resources)?;
        let current = self.host.observe_layout(key)?;
        ensure!(
            self.host.bindings(&pin, &key.bus_id)? == self.saved.bindings
                && current.configuration == self.saved.configuration
                && current.alternates == self.saved.alternates,
            "host USB configuration or drivers changed before takeover"
        );
        ensure!(
            self.host.usbfs_port(key)? == self.saved.port,
            "host USB parent observation changed"
        );
        self.port = Some(UsbfsPort::claim(&self.host, self.saved.port.clone())?);
        self.device = Some(self.host.open_usbfs(key)?);
        let pin = self.host.ensure_pin(key)?;
        crate::resources::ensure_still_idle(&self.host, &pin, &self.resources)?;
        let current = self.host.observe_layout(key)?;
        ensure!(
            self.host.bindings(&pin, &key.bus_id)? == self.saved.bindings
                && current.configuration == self.saved.configuration
                && current.alternates == self.saved.alternates,
            "host USB configuration or drivers changed before detachment"
        );
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("USBFS device unavailable for detachment"))?;
        self.is_mutated = true;
        device.quiesce(&self.saved.bindings)?;
        device.configure(0)?;
        let observed = self.host.observe_usbfs_layout(key)?;
        ensure!(
            observed.observed.configuration == 0 && observed.observed.alternates.is_empty(),
            "USBFS takeover did not clear the host configuration"
        );
        ensure!(
            self.host
                .bindings(&self.host.ensure_pin(key)?, &key.bus_id)?
                == vec![crate::DriverBinding {
                    interface: None,
                    driver: Some("usb".into())
                }],
            "USBFS takeover retained host interface drivers"
        );
        self.resources.clear();
        Ok(observed)
    }

    /// Transfer the only active device file; the parent retains only its separate hub authority.
    pub fn take_device(&mut self) -> Result<OwnedFd> {
        Ok(self
            .device
            .take()
            .context("USBFS device was already handed off")?
            .into_fd())
    }
}
