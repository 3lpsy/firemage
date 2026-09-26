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
    let (_, table) = crate::identifiers(id)?;
    let output = Command::new("nft")
        .args(["-j", "list", "table", "netdev", &table])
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
