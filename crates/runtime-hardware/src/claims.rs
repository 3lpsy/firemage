use anyhow::Result;
use firemage_hardware_usbip::{DeviceKey, UsbServiceClaims};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

#[derive(Clone, Default)]
pub(super) struct Claims(Arc<Mutex<BTreeMap<String, Claim>>>);

#[derive(Default)]
struct Claim {
    raw: Option<Uuid>,
    services: usize,
}

pub(super) struct ServiceClaims {
    claims: Claims,
    keys: Vec<String>,
    _host: Option<UsbServiceClaims>,
}

pub(super) struct PendingRawClaim {
    claims: Claims,
    key: DeviceKey,
    lease: Option<Uuid>,
}

impl PendingRawClaim {
    pub fn journaled(mut self) {
        self.lease = None;
    }
}

impl Drop for PendingRawClaim {
    fn drop(&mut self) {
        if let Some(lease) = self.lease {
            self.claims.release_raw(&self.key, lease);
        }
    }
}

pub(super) fn physical_key(key: &DeviceKey) -> String {
    format!("{}:{}", key.boot, key.bus_id)
}

impl Claims {
    pub fn pending_raw(&self, key: &DeviceKey, lease: Uuid) -> Result<PendingRawClaim> {
        self.raw(key, lease)?;
        Ok(PendingRawClaim {
            claims: self.clone(),
            key: key.clone(),
            lease: Some(lease),
        })
    }
    pub fn is_raw_reserved(&self) -> bool {
        self.0.lock().map_or(true, |claims| {
            claims.values().any(|claim| claim.raw.is_some())
        })
    }
    // The lock covers admission only; no guest I/O or catalog/VM lock is acquired while held.
    pub fn raw(&self, key: &DeviceKey, lease: Uuid) -> Result<()> {
        let mut claims = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("physical hardware claims unavailable"))?;
        let claim = claims.entry(physical_key(key)).or_default();
        firemage_errors::ensure_state!(
            claim.services == 0 && claim.raw.is_none_or(|old| old == lease),
            "USB device is held by another raw or host-service lease"
        );
        claim.raw = Some(lease);
        Ok(())
    }

    pub fn release_raw(&self, key: &DeviceKey, lease: Uuid) {
        let Ok(mut claims) = self.0.lock() else {
            return;
        };
        let key = physical_key(key);
        if claims
            .get(&key)
            .is_some_and(|claim| claim.raw == Some(lease))
        {
            claims.remove(&key);
        }
    }

    pub fn services(&self, keys: &[DeviceKey]) -> Result<ServiceClaims> {
        let mut keys: Vec<_> = keys.iter().map(physical_key).collect();
        keys.sort();
        keys.dedup();
        let mut claims = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("physical hardware claims unavailable"))?;
        firemage_errors::ensure_state!(
            keys.iter()
                .all(|key| claims.get(key).is_none_or(|claim| claim.raw.is_none())),
            "host-service device is held by a raw USB lease"
        );
        for key in &keys {
            claims.entry(key.clone()).or_default().services += 1;
        }
        Ok(ServiceClaims {
            claims: self.clone(),
            keys,
            _host: None,
        })
    }
}

impl ServiceClaims {
    pub fn with_host(mut self, host: UsbServiceClaims) -> Self {
        self._host = Some(host);
        self
    }
}

impl Drop for ServiceClaims {
    fn drop(&mut self) {
        let Ok(mut claims) = self.claims.0.lock() else {
            return;
        };
        for key in &self.keys {
            if let Some(claim) = claims.get_mut(key) {
                claim.services -= 1;
                if claim.services == 0 {
                    claims.remove(key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
