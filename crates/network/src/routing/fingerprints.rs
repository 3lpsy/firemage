use super::context::PROTOCOL;
pub(crate) use super::kernel_routes::{
    is_kernel_gateway_route, is_kernel_ipv6_link_route, mac_link_local,
};
pub(crate) use super::owned_route::Route;
use anyhow::Context;
use serde_json::Value;
use std::net::IpAddr;

pub(crate) fn numeric(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}
pub(crate) fn table(row: &Value) -> anyhow::Result<u32> {
    row.get("table")
        .map(|value| {
            numeric(value).or_else(|| match value.as_str()? {
                "main" => Some(254),
                "local" => Some(255),
                "default" => Some(253),
                _ => None,
            })
        })
        .unwrap_or(Some(254))
        .context("unknown route/rule table")
}
pub(crate) fn scope(row: &Value) -> Option<u32> {
    row.get("scope")
        .map(|value| {
            numeric(value).or_else(|| match value.as_str()? {
                "global" | "universe" => Some(0),
                "link" => Some(253),
                "host" => Some(254),
                _ => None,
            })
        })
        .unwrap_or(Some(0))
}
pub(crate) fn kind(row: &Value) -> Option<u32> {
    row.get("type")
        .map(|value| {
            numeric(value).or_else(|| match value.as_str()? {
                "unicast" => Some(1),
                "local" => Some(2),
                "anycast" => Some(4),
                "multicast" => Some(5),
                "unreachable" => Some(7),
                _ => None,
            })
        })
        .unwrap_or(Some(1))
}
pub(crate) fn exact_destination(row: &Value) -> Option<IpAddr> {
    let raw = row["dst"].as_str()?;
    let (address, prefix) = raw
        .split_once('/')
        .map_or((raw, None), |(address, prefix)| (address, Some(prefix)));
    let address: IpAddr = address.parse().ok()?;
    let maximum = if address.is_ipv6() { "128" } else { "32" };
    (prefix.is_none() || prefix == Some(maximum)).then_some(address)
}
pub(super) fn keys(row: &Value, allowed: &[&str]) -> bool {
    row.as_object()
        .is_some_and(|row| row.keys().all(|key| allowed.contains(&key.as_str())))
}
pub(super) fn is_empty_flags(row: &Value) -> bool {
    row.get("flags")
        .is_none_or(|flags| flags.as_array().is_some_and(Vec::is_empty))
}

pub(crate) fn is_owned_rule(row: &Value, table: u32, priority: u32) -> bool {
    keys(
        row,
        &["priority", "src", "table", "protocol", "action", "flags"],
    ) && numeric(&row["priority"]) == Some(priority)
        && numeric(&row["table"]) == Some(table)
        && numeric(&row["protocol"]) == Some(PROTOCOL)
        && row.get("src").is_none_or(|src| src == "all")
        && row.get("action").is_none_or(|action| action == "to_tbl")
        && is_empty_flags(row)
}

pub(crate) fn is_referencing_device(row: &Value, device: &str) -> bool {
    row["dev"].as_str() == Some(device)
        || row["nexthops"]
            .as_array()
            .is_some_and(|hops| hops.iter().any(|hop| is_referencing_device(hop, device)))
        || row["multipath"]
            .as_array()
            .is_some_and(|hops| hops.iter().any(|hop| is_referencing_device(hop, device)))
}
