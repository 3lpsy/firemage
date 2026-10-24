use serde_json::{Value, json};

pub fn policy_ids(spec: &Value) -> Vec<Value> {
    spec["egress_policies"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| {
            spec["egress_policy"]
                .as_str()
                .map(|id| vec![json!(id)])
                .unwrap_or_default()
        })
}

/// The existing single selector edits the first entry and preserves subsequent attachments.
pub fn set_first_policy(spec: &mut Value, id: &str) {
    let mut ids = policy_ids(spec);
    if !ids.is_empty() {
        ids.remove(0);
    }
    if !id.is_empty() {
        ids.insert(0, json!(id));
    }
    spec["egress_policies"] = json!(ids);
    if let Some(object) = spec.as_object_mut() {
        object.remove("egress_policy");
    }
}

/// Canonical ordered input replaces the entire attachment list, including an explicit empty list.
pub fn set_policies(spec: &mut Value, ids: &[String]) {
    spec["egress_policies"] = json!(ids);
    if let Some(object) = spec.as_object_mut() {
        object.remove("egress_policy");
        object.remove("egress");
    }
}
pub fn attachment_ids(spec: &Value) -> Vec<String> {
    policy_ids(spec)
        .into_iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}
pub fn append_policy(spec: &mut Value, id: &str) {
    let mut ids = attachment_ids(spec);
    if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
        ids.push(id.into());
    }
    set_policies(spec, &ids);
}
