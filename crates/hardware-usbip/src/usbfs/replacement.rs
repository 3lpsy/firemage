use super::{PreparedUsbfsDevice, UsbfsPort};
use crate::DeviceKey;
use anyhow::{Result, ensure};
use std::io::{Read, Seek, SeekFrom, Write};

impl PreparedUsbfsDevice {
    pub(super) fn restore_replacement(&mut self, current: &DeviceKey) -> Result<()> {
        // Only the surviving claimed parent could have suppressed this new connection's default probe.
        let parent = self.host.usbfs_port(current)?;
        if parent != self.saved.port {
            return Ok(());
        }
        let pin = self.host.ensure_pin(current)?;
        if pin
            .optional_text("bConfigurationValue")?
            .is_some_and(|value| value != "0")
        {
            return Ok(());
        }
        let mut authorized = pin.open_attribute("authorized", libc::O_RDWR)?;
        let mut value = String::new();
        (&mut authorized).take(16).read_to_string(&mut value)?;
        ensure!(
            matches!(value.trim(), "0" | "1"),
            "invalid replacement USB authorization state"
        );
        if value.trim() == "0" && self.saved.repair.as_ref() != Some(current) {
            return Ok(());
        }
        ensure!(
            self.saved.repair.as_ref() == Some(current),
            "persist the fresh replacement identity before host-only reprobe"
        );
        let before = value.trim().to_owned();
        self.port = Some(UsbfsPort::claim(&self.host, parent)?);
        self.host.ensure_current(current)?;
        let result = (|| {
            let pin = self.host.ensure_pin(current)?;
            if pin
                .optional_text("bConfigurationValue")?
                .is_some_and(|value| value != "0")
            {
                return Ok(());
            }
            let bindings = self.host.bindings(&pin, &current.bus_id)?;
            super::device::ensure_bindings(&bindings)?;
            ensure!(
                bindings.iter().any(|binding| binding.interface.is_none()
                    && binding.driver.as_deref() == Some("usb")),
                "replacement has another USB transport owner"
            );
            self.resources = crate::resources::ensure_idle(&self.host, &pin)?;
            authorized.seek(SeekFrom::Start(0))?;
            value.clear();
            (&mut authorized).take(16).read_to_string(&mut value)?;
            ensure!(
                before != "1" || value.trim() != "0",
                "replacement USB authorization changed during recovery"
            );
            ensure!(
                matches!(value.trim(), "0" | "1"),
                "replacement authorization changed"
            );
            // Both writes retain one kernel attribute object; a reused bus address cannot redirect them.
            authorized.seek(SeekFrom::Start(0))?;
            self.is_mutated = true;
            authorized.write_all(b"0")?;
            self.release_port()?;
            authorized.seek(SeekFrom::Start(0))?;
            authorized.write_all(b"1")?;
            self.host.ensure_current(current)?;
            ensure!(
                pin.number("bConfigurationValue", 10)? > 0,
                "replacement USB device default configuration remains pending"
            );
            Ok(())
        })();
        let released = self.release_port();
        result.and(released)
    }
}
