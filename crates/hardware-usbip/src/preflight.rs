use crate::{DriverBinding, UsbHost, directory::Directory};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::DescriptorLayout;
use std::collections::BTreeMap;

impl UsbHost {
    pub(crate) fn bindings(&self, pin: &Directory, bus_id: &str) -> Result<Vec<DriverBinding>> {
        let mut bindings = vec![DriverBinding {
            interface: None,
            driver: self.driver_name(pin)?,
        }];
        for name in pin.entries(1024)? {
            if name.starts_with(&format!("{bus_id}:")) {
                let interface = pin.child(&name)?;
                bindings.push(DriverBinding {
                    interface: Some(u8::try_from(interface.number("bInterfaceNumber", 16)?)?),
                    driver: self.driver_name(&interface)?,
                });
            }
        }
        bindings.sort_by_key(|binding| binding.interface);
        ensure!(
            bindings.len() <= 256,
            "USB driver binding count exceeds limit"
        );
        Ok(bindings)
    }

    pub(crate) fn driver_name(&self, pin: &Directory) -> Result<Option<String>> {
        let target = match pin.path.join("driver").canonicalize() {
            Ok(target) => target,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            target.parent() == Some(self.sysfs.join("bus/usb/drivers").as_path()),
            "USB driver is outside the trusted driver directory"
        );
        let name = target
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow::anyhow!("invalid USB driver name"))?;
        ensure_driver_name(name)?;
        Ok(Some(name.to_owned()))
    }
}

pub(crate) fn ensure_driver_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
        "invalid saved USB driver name"
    );
    Ok(())
}

pub(crate) fn ensure_supported(layout: &DescriptorLayout) -> Result<()> {
    let mut configurations = BTreeMap::<u8, BTreeMap<u8, bool>>::new();
    for interface in layout.interfaces() {
        let usable =
            !(interface.class == 8 && interface.subclass == 6 && interface.protocol == 0x62);
        let possible = configurations
            .entry(interface.configuration)
            .or_default()
            .entry(interface.number)
            .or_default();
        *possible |= usable;
    }
    ensure!(
        configurations
            .values()
            .any(|interfaces| interfaces.values().all(|usable| *usable)),
        "USB device requires bulk streams; this VHCI profile supports bulk-only storage alternatives"
    );
    Ok(())
}
