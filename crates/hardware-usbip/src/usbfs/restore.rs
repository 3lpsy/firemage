use super::{PreparedUsbfsDevice, UsbfsPort};
use crate::{DeviceKey, UsbHost};
use anyhow::{Result, ensure};

impl PreparedUsbfsDevice {
    /// Journal a newly observed replacement before its authorization toggle, including interrupted retries.
    pub fn prepare_restore(&mut self) -> Result<&super::SavedUsbfsDevice> {
        if !self.is_mutated && self.port.is_none() && self.saved.repair.is_none() {
            return Ok(&self.saved);
        }
        if let Some(current) = self.host.usbfs_connection(&self.saved.key)?
            && current != self.saved.key
            && self.host.usbfs_port(&current)? == self.saved.port
        {
            let pin = self.host.ensure_pin(&current)?;
            if self.saved.repair.as_ref() != Some(&current) {
                self.saved.repair = None;
                if pin
                    .optional_text("bConfigurationValue")?
                    .is_none_or(|value| value == "0")
                    && pin.text("authorized")? == "1"
                {
                    self.saved.repair = Some(current);
                }
            }
        }
        self.saved.ensure_valid()?;
        Ok(&self.saved)
    }

    /// Call only after the journal's complete worker cgroup is empty; retain the journal on any error.
    pub fn restore(&mut self) -> Result<()> {
        if !self.is_mutated && self.port.is_none() && self.saved.repair.is_none() {
            self.device.take();
            self.resources.clear();
            return Ok(());
        }
        self.device.take();
        let current = self.host.usbfs_connection(&self.saved.key)?;
        if current.as_ref() == Some(&self.saved.key) {
            if self.is_mutated {
                self.restore_original()?;
            }
            self.release_port()?;
        } else {
            self.release_port()?;
            if let Some(current) = current {
                self.restore_replacement(&current)?;
            }
        }
        self.resources.clear();
        self.saved.repair = None;
        self.is_mutated = false;
        Ok(())
    }

    fn restore_original(&mut self) -> Result<()> {
        let key = &self.saved.key;
        if self.is_original()? {
            return Ok(());
        }
        ensure!(
            self.host.usbfs_port(key)? == self.saved.port,
            "USB parent changed before restoration"
        );
        if self.port.is_none() {
            self.port = Some(UsbfsPort::claim(&self.host, self.saved.port.clone())?);
        }
        let device = self.host.open_usbfs(key)?;
        let pin = self.host.ensure_pin(key)?;
        let current = self.host.bindings(&pin, &key.bus_id)?;
        ensure!(
            current
                .iter()
                .any(|binding| binding.interface.is_none()
                    && binding.driver.as_deref() == Some("usb")),
            "USB device has another host transport owner"
        );
        // A daemon may have died after host probing resumed; never detach newly mounted or active resources.
        self.resources.clear();
        self.resources = crate::resources::ensure_idle(&self.host, &pin)?;
        device.quiesce(&current)?;
        device.configure(self.saved.configuration)?;
        self.release_port()?;
        for expected in &self.saved.bindings {
            let Some(interface) = expected.interface else {
                continue;
            };
            let pin = self.host.ensure_pin(&self.saved.key)?;
            let bindings = self.host.bindings(&pin, &self.saved.key.bus_id)?;
            let current = bindings
                .iter()
                .find(|binding| binding.interface == Some(interface))
                .ok_or_else(|| anyhow::anyhow!("original USB interface did not return"))?;
            ensure!(
                current.driver.is_none() || current.driver == expected.driver,
                "another driver claimed the original USB interface"
            );
            if expected.driver.is_some() && current.driver.is_none() {
                device.reconnect(interface)?;
            }
        }
        drop(device);
        ensure!(
            self.is_original()?,
            "original USB configuration, drivers or alternates were not restored"
        );
        Ok(())
    }

    fn is_original(&self) -> Result<bool> {
        let pin = self.host.ensure_pin(&self.saved.key)?;
        let current = self.host.observe_layout(&self.saved.key)?;
        Ok(current.configuration == self.saved.configuration
            && current.alternates == self.saved.alternates
            && self.host.bindings(&pin, &self.saved.key.bus_id)? == self.saved.bindings)
    }

    pub(super) fn release_port(&mut self) -> Result<()> {
        if let Some(mut port) = self.port.take() {
            port.release()?;
        }
        Ok(())
    }
}

impl UsbHost {
    pub(super) fn usbfs_connection(&self, previous: &DeviceKey) -> Result<Option<DeviceKey>> {
        previous.ensure_valid()?;
        ensure!(
            previous.boot == self.boot,
            "USBFS connection belongs to another host boot"
        );
        let pin = match self.pin(&previous.bus_id) {
            Ok(pin) => pin,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Ok(Some(crate::inventory::read_key(
            self,
            &pin,
            &previous.bus_id,
        )?))
    }
}
