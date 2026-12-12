use anyhow::Context;
use std::collections::BTreeMap;
use tokio::process::Command;

/// Packet and byte totals of one labelled rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counter {
    pub packets: u64,
    pub bytes: u64,
}

/// Reads `nft -j list table netdev <table>` and keys the rule counters by their comment.
pub async fn counters(id: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    let _guard = crate::services::network_lock().lock().await;
    let mut totals = crate::services::counter_offset(id)?;
    add_counters(&mut totals, raw_counters(id).await?);
    Ok(totals)
}

/// The already-banked prefix is excluded when a new capture interval starts.
pub fn counter_offset(id: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    crate::services::counter_offset(id)
}

pub(crate) fn add_counters(
    totals: &mut BTreeMap<String, Counter>,
    reading: BTreeMap<String, Counter>,
) {
    for (label, counter) in reading {
        let total = totals.entry(label).or_default();
        total.packets = total.packets.saturating_add(counter.packets);
        total.bytes = total.bytes.saturating_add(counter.bytes);
    }
}

pub(crate) async fn raw_counters(id: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    let (_, table) = crate::identifiers(id)?;
    let mut totals = table_counters("netdev", &table).await?;
    add_counters(&mut totals, raw_guard_counters(id).await?);
    Ok(totals)
}

pub(crate) async fn raw_guard_counters(id: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    let (_, table) = crate::identifiers(id)?;
    let mut totals = guard_counters(&format!("{table}services")).await?;
    add_counters(&mut totals, guard_counters(&format!("{table}icmp")).await?);
    Ok(totals)
}

// Earlier releases may not have both guard tables. Verify absence without hiding nft failures.
async fn guard_counters(table: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    match table_counters("inet", table).await {
        Ok(counters) => Ok(counters),
        Err(error) => {
            let output = Command::new("nft")
                .args(["-j", "list", "tables"])
                .output()
                .await?;
            anyhow::ensure!(
                output.status.success(),
                "nft failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let document: serde_json::Value =
                serde_json::from_slice(&output.stdout).context("nft tables json")?;
            let tables = document["nftables"]
                .as_array()
                .context("missing nft tables")?;
            if tables
                .iter()
                .any(|item| item["table"]["family"] == "inet" && item["table"]["name"] == table)
            {
                return Err(error);
            }
            Ok(BTreeMap::new())
        }
    }
}
async fn table_counters(family: &str, table: &str) -> anyhow::Result<BTreeMap<String, Counter>> {
    let output = Command::new("nft")
        .args(["-j", "list", "table", family, table])
        .output()
        .await?;
    anyhow::ensure!(
        output.status.success(),
        "nft failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    parse_counters(&output.stdout)
}

/// Pure parser of the JSON listing; only `comment` plus `counter` expressions matter.
pub fn parse_counters(json: &[u8]) -> anyhow::Result<BTreeMap<String, Counter>> {
    let document: serde_json::Value = serde_json::from_slice(json).context("nft json")?;
    let mut totals = BTreeMap::new();
    for item in document["nftables"].as_array().into_iter().flatten() {
        let Some(rule) = item.get("rule") else {
            continue;
        };
        let Some(comment) = rule["comment"].as_str() else {
            continue;
        };
        let counter = rule["expr"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|expr| expr.get("counter"))
            .map(|counter| Counter {
                packets: counter["packets"].as_u64().unwrap_or_default(),
                bytes: counter["bytes"].as_u64().unwrap_or_default(),
            });
        if let Some(counter) = counter {
            let entry: &mut Counter = totals.entry(comment.to_owned()).or_default();
            entry.packets += counter.packets;
            entry.bytes += counter.bytes;
        }
    }
    Ok(totals)
}
