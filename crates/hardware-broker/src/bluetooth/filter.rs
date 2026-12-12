use super::inventory::HostObject;
use firemage_hardware_bluetooth::{BluetoothValue as Value, DiscoveryFilter};
pub(crate) fn is_match(object: &HostObject, filter: &DiscoveryFilter) -> bool {
    if !filter.uuids.is_empty()
        && !matches!(object.properties.get("UUIDs"),Some(Value::Strings(values)) if filter.uuids.iter().any(|uuid|values.iter().any(|value|value.eq_ignore_ascii_case(uuid))))
    {
        return false;
    }
    let rssi = match object.properties.get("RSSI") {
        Some(Value::I16(value)) => Some(*value),
        _ => None,
    };
    if filter
        .rssi
        .is_some_and(|minimum| rssi.is_none_or(|value| value < minimum))
    {
        return false;
    }
    if let Some(maximum) = filter.pathloss {
        let power = match object.properties.get("TxPower") {
            Some(Value::I16(value)) => Some(*value),
            _ => None,
        };
        if power
            .zip(rssi)
            .is_none_or(|(power, rssi)| i32::from(power) - i32::from(rssi) > i32::from(maximum))
        {
            return false;
        }
    }
    true
}
