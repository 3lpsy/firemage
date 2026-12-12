use crate::{DeviceKey, UsbHost};
use anyhow::{Context, Result, ensure};

impl UsbHost {
    /// Resolves Linux usbmuxd metadata to one pinned connection, never a VID/PID-only selector.
    pub fn usbmuxd_device(&self, location: u32, product: u16, serial: &str) -> Result<DeviceKey> {
        ensure!(
            location >> 16 > 0 && (1..=127).contains(&(location & 0xffff)),
            "usbmuxd physical location is unavailable"
        );
        ensure!(
            (8..=128).contains(&serial.len())
                && serial.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
            "invalid usbmuxd serial identity"
        );
        let inventory = self.inventory()?;
        let matches: Vec<_> = inventory
            .devices
            .into_iter()
            .filter(|device| {
                device.key.devid() == location
                    && device.product == product
                    && device
                        .serial
                        .as_deref()
                        .is_some_and(|raw| is_serial_match(raw, serial))
            })
            .collect();
        ensure!(
            matches.len() == 1,
            "usbmuxd device has no unique current physical USB identity"
        );
        let key = matches
            .into_iter()
            .next()
            .context("missing USB correlation")?
            .key;
        self.ensure_current(&key)?;
        Ok(key)
    }
}

pub(crate) fn is_serial_match(raw: &str, service: &str) -> bool {
    // usbmuxd inserts exactly one hyphen into 24-byte USB serials, after the eighth byte.
    raw == service
        || (raw.len() == 24
            && raw.is_ascii()
            && service.len() == 25
            && service.as_bytes()[8] == b'-'
            && raw.as_bytes()[..8] == service.as_bytes()[..8]
            && raw.as_bytes()[8..] == service.as_bytes()[9..])
}
