use serde_json::Value;
use std::collections::BTreeSet;

/// Only finished runs can be deleted; the active run's disk is still attached.
pub fn is_deletable(run: &Value) -> bool {
    matches!(run["state"].as_str(), Some("stopped" | "failed"))
}

pub fn toggle(selected: &BTreeSet<String>, id: &str) -> BTreeSet<String> {
    let mut next = selected.clone();
    if !next.remove(id) {
        next.insert(id.to_owned());
    }
    next
}

pub fn is_all_selected(selected: &BTreeSet<String>, deletable: &[String]) -> bool {
    !deletable.is_empty() && deletable.iter().all(|id| selected.contains(id))
}

/// Selects every deletable run, or clears the selection when all are already chosen.
pub fn toggle_all(selected: &BTreeSet<String>, deletable: &[String]) -> BTreeSet<String> {
    if is_all_selected(selected, deletable) {
        BTreeSet::new()
    } else {
        deletable.iter().cloned().collect()
    }
}
