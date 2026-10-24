use super::inventory::HostObject;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::BluetoothObjectKind as Kind;
use std::collections::BTreeMap;

pub const MAX_ADAPTERS: usize = 16;

/// The BlueZ adapters Firemage uses: a configured list, or every adapter with a canonical
/// `/org/bluez/hciN` path, re-read on each inventory refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterScope {
    All,
    Only(Vec<String>),
}
impl Default for AdapterScope {
    fn default() -> Self {
        Self::Only(Vec::new())
    }
}
impl From<Option<Vec<String>>> for AdapterScope {
    fn from(adapters: Option<Vec<String>>) -> Self {
        adapters.map_or(Self::All, Self::Only)
    }
}
impl AdapterScope {
    pub fn ensure_valid(&self) -> Result<()> {
        if let Self::Only(adapters) = self {
            ensure!(
                !adapters.is_empty() && adapters.len() <= MAX_ADAPTERS,
                "invalid Bluetooth adapters"
            );
            for address in adapters {
                firemage_hardware_types::ensure_bluetooth_address(address)?;
            }
        }
        Ok(())
    }
    /// The configured list, or the live canonical adapters in kernel index order.
    pub(crate) fn addresses(&self, objects: &BTreeMap<String, HostObject>) -> Vec<String> {
        let Self::Only(adapters) = self else {
            let mut live: Vec<_> = objects
                .iter()
                .filter(|(_, object)| object.kind == Kind::Adapter)
                .filter_map(|(path, object)| {
                    Some((canonical_index(path)?, object.string("Address").ok()?))
                })
                .collect();
            live.sort();
            live.truncate(MAX_ADAPTERS);
            return live
                .into_iter()
                .map(|(_, address)| address.to_owned())
                .collect();
        };
        adapters.clone()
    }
}

/// The kernel index of a canonical BlueZ adapter path such as `/org/bluez/hci3`.
pub(crate) fn canonical_index(path: &str) -> Option<u16> {
    let index = path
        .strip_prefix("/org/bluez/hci")
        .and_then(|number| number.parse::<u16>().ok())?;
    (path == format!("/org/bluez/hci{index}")).then_some(index)
}
