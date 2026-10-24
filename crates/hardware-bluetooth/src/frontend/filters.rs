use crate::DiscoveryFilter;
use anyhow::{Result, ensure};
use std::collections::HashMap;
use zbus::zvariant::OwnedValue;
pub(super) fn discovery_filter(mut values: HashMap<String, OwnedValue>) -> Result<DiscoveryFilter> {
    let filter = DiscoveryFilter {
        uuids: values
            .remove("UUIDs")
            .map(Vec::<String>::try_from)
            .transpose()?
            .unwrap_or_default(),
        rssi: values.remove("RSSI").map(i16::try_from).transpose()?,
        pathloss: values.remove("Pathloss").map(u16::try_from).transpose()?,
        duplicate_data: values
            .remove("DuplicateData")
            .map(bool::try_from)
            .transpose()?
            .unwrap_or(false),
    };
    if let Some(value) = values.remove("Transport") {
        ensure!(
            matches!(String::try_from(value)?.as_str(), "le" | "auto"),
            "Bluetooth scan transport denied"
        );
    }
    ensure!(values.is_empty(), "unsupported Bluetooth discovery filter");
    filter.ensure_valid()?;
    Ok(filter)
}
