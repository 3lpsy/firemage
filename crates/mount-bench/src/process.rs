use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn identity(pid: u32, role: &str) -> Option<Value> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<_> = text.rsplit_once(") ")?.1.split_whitespace().collect();
    Some(json!({"pid":pid,"role":role,"proc_starttime":fields.get(19)?.parse::<u64>().ok()?}))
}
pub fn tree(peers: &[u32]) -> Vec<Value> {
    let root = std::process::id();
    let mut todo = vec![root];
    let mut visited = BTreeSet::new();
    let mut result = Vec::new();
    while let Some(pid) = todo.pop() {
        if !visited.insert(pid) || visited.len() > 128 {
            continue;
        }
        let role = if pid == root {
            "coordinator"
        } else if peers.contains(&pid) {
            "endpoint"
        } else {
            "worker"
        };
        if let Some(value) = identity(pid, role) {
            result.push(value);
        }
        if let Ok(children) = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) {
            todo.extend(
                children
                    .split_whitespace()
                    .filter_map(|s| s.parse::<u32>().ok()),
            );
        }
    }
    result
}
pub fn io_counters() -> Option<BTreeMap<String, u64>> {
    let text = std::fs::read_to_string("/proc/self/io").ok()?;
    text.lines()
        .map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.to_owned(), value.trim().parse().ok()?))
        })
        .collect()
}
pub fn delta(before: Option<BTreeMap<String, u64>>) -> Option<BTreeMap<String, u64>> {
    let before = before?;
    Some(
        io_counters()?
            .into_iter()
            .filter_map(|(key, value)| Some((key.clone(), value.checked_sub(*before.get(&key)?)?)))
            .collect(),
    )
}
