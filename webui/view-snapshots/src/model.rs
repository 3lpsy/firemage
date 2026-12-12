use firemage_webui_component_controls::size;
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

/// Catalog filter values: "" (all), `trusted`, `untrusted` or `vm:{source VM name}`.
pub fn is_shown(snapshot: &Value, query: &str, filter: &str) -> bool {
    let query = query.to_lowercase();
    let matches = text(snapshot, "alias").to_lowercase().contains(&query)
        || text(snapshot, "source_vm_name")
            .to_lowercase()
            .contains(&query);
    matches
        && match filter {
            "" => true,
            "trusted" => snapshot["trusted"] == true,
            "untrusted" => snapshot["trusted"] != true,
            other => other
                .strip_prefix("vm:")
                .is_some_and(|name| text(snapshot, "source_vm_name") == name),
        }
}
/// Distinct source VM names of the loaded rows, sorted, for the filter options.
pub fn source_names(snapshots: &[Value]) -> Vec<String> {
    let mut names: Vec<String> = snapshots
        .iter()
        .map(|snapshot| text(snapshot, "source_vm_name"))
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}
/// Totals line of the listed rows: "3 snapshots · 14.2 GiB".
pub fn totals(snapshots: &[Value]) -> String {
    let bytes: u64 = snapshots
        .iter()
        .map(|snapshot| snapshot["size_bytes"].as_u64().unwrap_or(0))
        .sum();
    let noun = if snapshots.len() == 1 {
        "snapshot"
    } else {
        "snapshots"
    };
    format!("{} {noun} · {}", snapshots.len(), size(bytes))
}

pub async fn snapshots() -> Result<Vec<Value>, String> {
    let value = get("/v1/snapshots").await?;
    serde_json::from_value::<Vec<firemage_wire::Snapshot>>(value.clone())
        .map_err(|error| format!("Could not read snapshots: {error}"))?;
    Ok(value.as_array().cloned().unwrap_or_default())
}
pub async fn vms() -> Result<Vec<Value>, String> {
    let value = get("/v1/vms").await?;
    value
        .as_array()
        .cloned()
        .ok_or_else(|| "Could not read VMs".into())
}
pub fn is_capture_target(vm: &Value) -> bool {
    text(vm, "state") == "paused" && is_managed_jailed(vm)
}
pub fn is_source_vm(vm: &Value, snapshot: &Value) -> bool {
    snapshot["source_vm_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty() && vm["id"].as_str() == Some(id))
}
pub fn snapshot_choice(snapshot: &Value) -> String {
    format!("{} ({})", text(snapshot, "alias"), text(snapshot, "id"))
}
pub fn vm_choice(vm: &Value) -> String {
    format!("{} ({})", vm_name(vm), text(vm, "id"))
}
pub fn vm_name(vm: &Value) -> String {
    text(&vm["spec"], "name")
}
pub fn is_restore_target(vm: &Value, snapshot: &Value) -> bool {
    matches!(text(vm, "state").as_str(), "stopped" | "defined" | "failed")
        && is_managed_jailed(vm)
        && vm["spec"]["vcpus"] == snapshot["vcpus"]
        && vm["spec"]["memory_mib"] == snapshot["memory_mib"]
}
fn is_managed_jailed(vm: &Value) -> bool {
    vm["spec"]["security"]["mode"] == "jailed" && vm["spec"]["socket"].is_null()
}
