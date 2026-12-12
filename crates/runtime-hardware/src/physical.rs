use super::{claims::ServiceClaims, resolve::Resolved};
use crate::HardwareBroker;
use anyhow::{Context, Result, ensure};
use firemage_hardware_usbip::{DeviceKey, UsbHost, UsbServiceClaims};
use std::sync::Arc;

impl HardwareBroker<'_> {
    pub(super) async fn service_physical_claims(
        &self,
        resolved: &Resolved,
    ) -> Result<ServiceClaims> {
        if resolved.usbmuxd.is_empty() && resolved.bluetooth.is_empty() {
            return self.hardware.claims.services(&[]);
        }
        let physical = self.service_physical_keys(resolved).await;
        let (host, keys) = match physical {
            Ok(physical) => physical,
            Err(error) if self.is_raw_usb_enabled() || self.hardware.claims.is_raw_reserved() => {
                return Err(error);
            }
            Err(_) => {
                // Legacy brokers may omit physical metadata; their host-wide claim excludes raw USB.
                let host = UsbServiceClaims::unmapped()?;
                return Ok(self.hardware.claims.services(&[])?.with_host(host));
            }
        };
        let claims = if keys.is_empty() {
            self.hardware.claims.services(&[])?
        } else {
            let host_claims = host.claim_service_devices(&keys)?;
            self.hardware.claims.services(&keys)?.with_host(host_claims)
        };
        if let Some(watcher) = &self.hardware_backends().await?.usbmuxd {
            let inventory = watcher
                .inventory
                .read()
                .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?;
            for (_, observation) in &resolved.usbmuxd {
                inventory.ensure_current(observation)?;
            }
        }
        // Re-resolve after locking so a replacement adapter cannot inherit the earlier admission.
        let (_, current) = self.service_physical_keys(resolved).await?;
        ensure!(
            keys == current,
            "physical host-service device changed during admission"
        );
        for key in &keys {
            host.ensure_current(key)?;
        }
        Ok(claims)
    }

    async fn service_physical_keys(
        &self,
        resolved: &Resolved,
    ) -> Result<(Arc<UsbHost>, Vec<DeviceKey>)> {
        let host = self.usb_host().await?;
        let mut keys = Vec::new();
        for (_, observation) in &resolved.usbmuxd {
            keys.push(host.usbmuxd_device(
                observation.location_id.context(
                    "usbmuxd omitted the USB location required for raw-device conflict checks",
                )?,
                observation.product_id,
                &observation.udid,
            )?);
        }
        if !resolved.bluetooth.is_empty() {
            keys.extend(self.bluetooth_physical_keys().await?);
        }
        keys.sort();
        keys.dedup();
        Ok((host, keys))
    }

    pub(super) async fn ensure_raw_physical_admission(&self, key: &DeviceKey) -> Result<()> {
        let is_every_adapter = self
            .host
            .config()
            .hardware
            .as_ref()
            .and_then(|config| config.bluetooth.as_ref())
            .is_some_and(|bluetooth| bluetooth.adapters.is_none());
        for adapter in self.bluetooth_physical_keys().await? {
            ensure!(
                super::claims::physical_key(&adapter) != super::claims::physical_key(key),
                "USB device is a Bluetooth adapter in use; disable that adapter before raw attachment{}",
                if is_every_adapter {
                    ", or list adapters in [server.hardware.bluetooth] to exclude it"
                } else {
                    ""
                }
            );
        }
        self.usb_host().await?.ensure_current(key)
    }

    /// USB identities of the adapters Bluetooth uses: the configured list or, when omitted,
    /// every live BlueZ adapter. Fails closed while BlueZ is unreachable.
    async fn bluetooth_physical_keys(&self) -> Result<Vec<DeviceKey>> {
        if self
            .host
            .config()
            .hardware
            .as_ref()
            .and_then(|config| config.bluetooth.as_ref())
            .is_none()
        {
            return Ok(Vec::new());
        }
        let backends = self.hardware_backends().await?;
        let watcher = backends
            .bluetooth
            .as_ref()
            .context("configured Bluetooth adapter is unavailable for USB conflict checks")?;
        let host = self.usb_host().await?;
        let addresses = watcher
            .adapter_addresses()
            .context("configured Bluetooth adapter is unavailable for USB conflict checks")?;
        let mut keys = Vec::new();
        for address in &addresses {
            let adapter = watcher.adapter(address).await?;
            if let Some(key) = host.bluetooth_device(adapter.index())? {
                keys.push(key);
            }
            watcher.ensure_adapter_current(&adapter).await?;
        }
        Ok(keys)
    }
}
