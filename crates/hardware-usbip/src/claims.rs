#![allow(unsafe_code)]
use crate::{DeviceKey, UsbHost};
use anyhow::{Result, ensure};
use std::fs::File;

mod store;
use store::Store;

/// Retains both the physical-device claim and admission against uncorrelated services.
pub struct UsbRawClaim {
    _device: File,
    _raw: File,
}

/// Shared host-device claims live as long as the forwarding authority using them.
pub struct UsbServiceClaims {
    _files: Vec<File>,
}

// Recovery holds the saved bus claim even after unplug, before inspecting a replacement.
pub(crate) fn claim_lock(host: &UsbHost, key: &DeviceKey) -> Result<UsbRawClaim> {
    key.ensure_valid()?;
    ensure!(
        key.boot == host.boot,
        "USB claim belongs to another host boot"
    );
    let store = Store::host(host)?;
    let admission = store.lock("admission", libc::LOCK_EX)?;
    let unknown = store.lock("unknown-services", libc::LOCK_EX)?;
    let raw = store.lock("raw-leases", libc::LOCK_SH)?;
    let device = store.lock(&key.bus_id, libc::LOCK_EX)?;
    drop(unknown);
    drop(admission);
    Ok(UsbRawClaim {
        _device: device,
        _raw: raw,
    })
}

impl UsbHost {
    pub fn claim_service_devices(&self, keys: &[DeviceKey]) -> Result<UsbServiceClaims> {
        ensure!(keys.len() <= 512, "USB service claim count exceeds limit");
        // Read-only sentinels let provisioned non-root services participate without creating paths.
        if !self.is_fixture && unsafe { libc::geteuid() } != 0 {
            return UsbServiceClaims::unmapped();
        }
        for key in keys {
            self.ensure_current(key)?;
        }
        let store = Store::host(self)?;
        let admission = store.lock("admission", libc::LOCK_EX)?;
        let mut keys: Vec<_> = keys.iter().collect();
        keys.sort_by(|left, right| left.bus_id.cmp(&right.bus_id));
        keys.dedup_by(|left, right| left.bus_id == right.bus_id);
        let mut files = Vec::new();
        for key in keys {
            self.ensure_current(key)?;
            files.push(store.lock(&key.bus_id, libc::LOCK_SH)?);
            self.ensure_current(key)?;
        }
        drop(admission);
        Ok(UsbServiceClaims { _files: files })
    }
}

impl UsbServiceClaims {
    /// Services without trustworthy physical metadata conservatively exclude all raw leases.
    pub fn unmapped() -> Result<Self> {
        Self::unknown(&Store::production()?)
    }

    fn unknown(store: &Store) -> Result<Self> {
        let admission = store.lock("admission", libc::LOCK_EX)?;
        let raw = store.lock("raw-leases", libc::LOCK_EX)?;
        let unknown = store.lock("unknown-services", libc::LOCK_SH)?;
        drop(raw);
        drop(admission);
        Ok(Self {
            _files: vec![unknown],
        })
    }
}

#[cfg(test)]
mod tests;
