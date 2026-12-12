use super::case::Case;
use super::inventory::{GUEST_CASES, SHARDS, full_matrix};
use std::collections::{BTreeMap, BTreeSet};

/// The shard a case runs in: bulk by mode and size, idle split in two, the rest by family.
fn shard_of(case: &Case) -> String {
    const FIRST_IDLE: [&str; 5] = [
        "idle-10000-nanoseconds",
        "idle-10000-whole-seconds",
        "idle-80000-nanoseconds",
        "idle-80000-whole-seconds",
        "idle-99300-nanoseconds",
    ];
    match case.family {
        "bulk" => {
            let size = match case.count {
                1 => "large",
                4096 => "medium",
                _ => "tiny",
            };
            format!("bulk-{}-{size}", case.mode)
        }
        "idle" if FIRST_IDLE.contains(&case.name.as_str()) => "idle-a".into(),
        "idle" => "idle-b".into(),
        "interactive" | "conflict" => "interactive".into(),
        "special" | "sharing" => "special".into(),
        family => family.into(),
    }
}

/// Every shard's case names; engine shards partition the matrix exactly.
pub fn shard_inventory() -> crate::error::Outcome<BTreeMap<&'static str, Vec<String>>> {
    let mut inventory: BTreeMap<&'static str, Vec<String>> =
        SHARDS.iter().map(|shard| (*shard, Vec::new())).collect();
    for case in full_matrix() {
        let shard = shard_of(&case);
        let slot = inventory.get_mut(shard.as_str()).ok_or_else(|| {
            crate::error::Failure::failed(format!("case {} names unknown shard {shard}", case.name))
        })?;
        slot.push(case.name);
    }
    inventory.insert(
        "guests",
        GUEST_CASES.iter().map(|name| name.to_string()).collect(),
    );
    let names: Vec<&String> = SHARDS
        .iter()
        .filter(|shard| **shard != "guests")
        .flat_map(|shard| &inventory[shard])
        .collect();
    let unique: BTreeSet<&String> = names.iter().copied().collect();
    if names.len() != unique.len() || unique.len() != full_matrix().len() {
        return Err(crate::error::Failure::failed(
            "shard inventory is not an exact partition of the full matrix",
        ));
    }
    Ok(inventory)
}
