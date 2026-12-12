use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::BluetoothObjectKind;
use std::sync::Arc;
use uuid::Uuid;

use super::BluetoothWatcher;
use crate::bluetooth::{AdapterScope, BluetoothInventory, ManagedObjects};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothAdapter {
    index: u16,
    address: String,
    epoch: Uuid,
    object: Uuid,
}

impl BluetoothAdapter {
    pub fn index(&self) -> u16 {
        self.index
    }
}

impl BluetoothWatcher {
    /// Resolve a configured adapter using the authenticated current BlueZ owner, never a guessed sysfs address.
    pub async fn adapter(&self, address: &str) -> Result<BluetoothAdapter> {
        firemage_hardware_types::ensure_bluetooth_address(address)?;
        let backend = self
            .backend()
            .ok_or_else(|| anyhow::anyhow!("Bluetooth backend unavailable"))?;
        let observation = resolve(
            &*self
                .inventory
                .read()
                .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?,
            address,
        )?;
        // Only the watcher writes inventory; an older lookup snapshot must never recreate a removed object.
        ensure_snapshot(&observation, self.snapshot(&backend).await?)?;
        backend.ensure_epoch().await?;
        ensure!(
            self.backend()
                .is_some_and(|current| Arc::ptr_eq(&current, &backend)),
            "Bluetooth backend changed"
        );
        ensure!(
            resolve(
                &*self
                    .inventory
                    .read()
                    .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?,
                address
            )? == observation,
            "Bluetooth adapter changed"
        );
        Ok(observation)
    }

    /// Call after the physical USB lookup before committing a claim; daemon/object replacement expires the result.
    pub async fn ensure_adapter_current(&self, observation: &BluetoothAdapter) -> Result<()> {
        ensure!(
            self.adapter(&observation.address).await? == *observation,
            "Bluetooth adapter observation expired"
        );
        Ok(())
    }
}

fn ensure_snapshot(observation: &BluetoothAdapter, objects: ManagedObjects) -> Result<()> {
    let mut snapshot = BluetoothInventory::default();
    snapshot.begin(AdapterScope::Only(vec![observation.address.clone()]));
    snapshot.replace(objects)?;
    let current = resolve(&snapshot, &observation.address)?;
    ensure!(
        current.index == observation.index,
        "Bluetooth adapter mapping changed"
    );
    Ok(())
}

fn resolve(inventory: &BluetoothInventory, address: &str) -> Result<BluetoothAdapter> {
    firemage_hardware_types::ensure_bluetooth_address(address)?;
    ensure!(
        !inventory.epoch.is_nil() && inventory.adapters().iter().any(|in_use| in_use == address),
        "configured Bluetooth adapter unavailable"
    );
    let mut matches = inventory.objects.iter().filter(|(_, object)| {
        object.kind == BluetoothObjectKind::Adapter
            && object.string("Address").is_ok_and(|value| value == address)
    });
    let (path, object) = matches
        .next()
        .ok_or_else(|| anyhow::anyhow!("Bluetooth adapter unavailable"))?;
    ensure!(
        matches.next().is_none(),
        "Bluetooth adapter address is ambiguous"
    );
    let index = crate::bluetooth::scope::canonical_index(path)
        .ok_or_else(|| anyhow::anyhow!("Bluetooth adapter has no canonical kernel index"))?;
    Ok(BluetoothAdapter {
        index,
        address: address.into(),
        epoch: inventory.epoch,
        object: object.id,
    })
}

#[cfg(test)]
mod tests;
