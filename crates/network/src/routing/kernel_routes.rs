use super::fingerprints::{exact_destination, keys, kind, numeric, scope, table};
use serde_json::Value;
use std::net::IpAddr;

// Only kernel-created exact local/link routes for the recorded gateway may disappear with the TAP.
pub(crate) fn is_kernel_gateway_route(row: &Value, gateway: IpAddr, device: &str) -> bool {
    if !keys(
        row,
        &[
            "dst", "table", "type", "protocol", "scope", "dev", "prefsrc", "metric", "flags",
            "pref",
        ],
    ) || !(numeric(&row["protocol"]) == Some(2) || row["protocol"] == "kernel")
        || exact_destination(row) != Some(gateway)
        || row["dev"].as_str() != Some(device)
    {
        return false;
    }
    let route_table = table(row).ok();
    let metric = row.get("metric").map(numeric).unwrap_or(Some(0));
    let shape = if gateway.is_ipv6() {
        matches!(
            (kind(row), scope(row), route_table, metric),
            (Some(2), Some(0 | 254), Some(255), Some(0)) | (Some(1), Some(0), Some(254), Some(256))
        )
    } else {
        matches!(
            (kind(row), scope(row), route_table, metric),
            (Some(2), Some(254), Some(255), Some(0)) | (Some(1), Some(253), Some(254), Some(0))
        )
    };
    shape
        && row
            .get("prefsrc")
            .is_none_or(|v| v.as_str().and_then(|s| s.parse::<IpAddr>().ok()) == Some(gateway))
        && row.get("pref").is_none_or(|v| v == "medium" || v == 0)
        && row.get("flags").is_none_or(|v| {
            v.as_array()
                .is_some_and(|v| v.is_empty() || v == &[Value::from("linkdown")])
        })
}

pub(crate) fn is_kernel_ipv6_link_route(row: &Value, mac: &str, device: &str) -> bool {
    if !keys(
        row,
        &[
            "dst", "table", "type", "protocol", "scope", "dev", "prefsrc", "metric", "flags",
            "pref",
        ],
    ) || !(numeric(&row["protocol"]) == Some(2) || row["protocol"] == "kernel")
        || row["dev"].as_str() != Some(device)
        || row
            .get("pref")
            .is_some_and(|v| v != "medium" && v != &Value::from(0))
        || row.get("flags").is_some_and(|v| {
            !v.as_array()
                .is_some_and(|v| v.is_empty() || v == &[Value::from("linkdown")])
        })
    {
        return false;
    }
    let Some(local) = mac_link_local(mac) else {
        return false;
    };
    let metric = row.get("metric").map(numeric).unwrap_or(Some(0));
    let kind = kind(row);
    let destination = row["dst"].as_str();
    let shape = match (kind, scope(row), table(row).ok(), metric) {
        (Some(2), Some(0 | 254), Some(255), Some(0)) => {
            exact_destination(row) == Some(IpAddr::V6(local))
        }
        (Some(4), Some(0), Some(255), Some(0)) => {
            // The kernel adds subnet-router anycast for the MAC-derived link-local /64.
            let subnet = std::net::Ipv6Addr::from(u128::from(local) & (u128::MAX << 64));
            exact_destination(row) == Some(IpAddr::V6(subnet)) && row.get("prefsrc").is_none()
        }
        (Some(1), Some(0 | 253), Some(254), Some(256)) => destination == Some("fe80::/64"),
        (Some(5), Some(0), Some(255), Some(256)) => destination == Some("ff00::/8"),
        _ => false,
    };
    shape
        && row.get("prefsrc").is_none_or(|v| {
            v.as_str()
                .and_then(|s| s.parse::<std::net::Ipv6Addr>().ok())
                == Some(local)
        })
}

pub(crate) fn mac_link_local(mac: &str) -> Option<std::net::Ipv6Addr> {
    let bytes = mac
        .split(':')
        .map(|part| u8::from_str_radix(part, 16))
        .collect::<Result<Vec<_>, _>>();
    let Ok(bytes) = bytes else {
        return None;
    };
    if bytes.len() != 6 {
        return None;
    }
    let local = std::net::Ipv6Addr::new(
        0xfe80,
        0,
        0,
        0,
        u16::from_be_bytes([bytes[0] ^ 2, bytes[1]]),
        u16::from_be_bytes([bytes[2], 0xff]),
        u16::from_be_bytes([0xfe, bytes[3]]),
        u16::from_be_bytes([bytes[4], bytes[5]]),
    );
    Some(local)
}
