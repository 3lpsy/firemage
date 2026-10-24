use firemage_webui_provider_api::text;
use serde_json::{Value, json};

pub fn rows(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}
pub fn usage(value: &Value, kind: &str) -> usize {
    value[format!("{kind}_count")]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_else(|| value[format!("{kind}s")].as_array().map_or(0, Vec::len))
}
/// Catalog sub-line: "1 HTTP rule · no tunnels", "HTTP off · 2 tunnels".
pub fn policy_summary(value: &Value) -> String {
    let count = |n: usize, noun: &str| match n {
        0 => format!("no {noun}s"),
        1 => format!("1 {noun}"),
        n => format!("{n} {noun}s"),
    };
    let http = match value["policy"]["http"]["rules"].as_array() {
        Some(rules) => count(rules.len(), "HTTP rule"),
        None => "HTTP off".into(),
    };
    let tunnels = value["policy"]["tunnels"].as_array().map_or(0, Vec::len);
    let socks = value["policy"]["socks"].as_array().map_or(0, Vec::len);
    let suffix = if socks > 0 {
        format!(" · {}", count(socks, "SOCKS rule"))
    } else {
        String::new()
    };
    format!("{http} · {}{suffix}", count(tunnels, "tunnel"))
}
/// Distinct routes used by HTTP allows and TCP tunnels.
pub fn upstream_label(value: &Value, proxies: &[Value]) -> String {
    let policy = &value["policy"];
    let routes = policy["http"]["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|rule| !crate::model::is_deny(rule))
        .chain(policy["tunnels"].as_array().into_iter().flatten())
        .chain(
            policy["socks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|rule| !crate::model::is_deny(rule)),
        )
        .map(|row| route_label(row, proxies))
        .collect::<std::collections::BTreeSet<_>>();
    if routes.is_empty() {
        "None".into()
    } else {
        routes.into_iter().collect::<Vec<_>>().join(", ")
    }
}
pub fn route_label(row: &Value, proxies: &[Value]) -> String {
    if crate::model::is_unix(row) {
        return "Host socket".into();
    }
    let route = if row["connection"].is_object() {
        &row["connection"]["route"]
    } else {
        &row["upstream"]
    };
    match route["mode"].as_str() {
        Some("direct") => "Direct".into(),
        Some("proxy") => {
            let id = &route["proxy"];
            proxies
                .iter()
                .find(|proxy| proxy["id"] == *id)
                .map(|proxy| text(proxy, "alias"))
                .unwrap_or_else(|| "Unavailable proxy".into())
        }
        _ => "Migration required".into(),
    }
}
/// Duplicate keeps each route while removing identity and usage; the alias gains `-copy`
/// within the alias rule.
pub fn duplicate_source(value: &Value) -> Value {
    let alias = firemage_wire::alias_from(&text(value, "alias"), "-copy")
        .unwrap_or_else(|| "policy-copy".into());
    json!({"alias": alias, "policy": value["policy"].clone()})
}
pub fn running(value: &Value) -> usize {
    value["vms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|vm| matches!(vm["state"].as_str(), Some("running" | "paused")))
        .count()
}
pub fn vm_label(vm: &Value) -> String {
    let name = vm["name"]
        .as_str()
        .or(vm["spec"]["name"].as_str())
        .unwrap_or("VM");
    let id = text(vm, "id");
    format!("{name} ({})", id.chars().take(8).collect::<String>())
}
/// Create/update body; `previous` is the stored alias an edit may keep.
pub fn policy_input(
    alias: &str,
    mut policy: Value,
    ca: &str,
    previous: Option<&str>,
) -> Result<Value, String> {
    if alias.trim().is_empty() {
        return Err("Enter a unique policy alias.".into());
    }
    firemage_wire::ensure_alias_change("egress policy alias", alias.trim(), previous)
        .map_err(|e| e.to_string())?;
    if policy["http"].is_object() {
        policy["http"]["port"] = json!(3128);
        if ca.trim().is_empty() {
            policy["http"]
                .as_object_mut()
                .unwrap()
                .remove("upstream_ca_pem");
        } else {
            policy["http"]["upstream_ca_pem"] = json!(ca);
        }
    }
    let parsed: firemage_wire::EgressPolicy =
        serde_json::from_value(policy.clone()).map_err(|e| e.to_string())?;
    parsed.validate().map_err(|e| e.to_string())?;
    Ok(json!({"alias":alias.trim(),"policy":policy}))
}

#[cfg(test)]
#[path = "tests/catalog_model_tests.rs"]
mod tests;
