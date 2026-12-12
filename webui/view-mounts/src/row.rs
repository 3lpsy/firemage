use crate::{grants::Grants, model::source_label};
use dioxus::prelude::*;
use firemage_webui_component_controls::RowDisclosure;
use firemage_webui_provider_api::text;
use serde_json::Value;
#[component]
pub fn MountRow(
    row: Value,
    health: std::collections::BTreeMap<String, Result<firemage_mount_types::VmMountStatus, String>>,
    retained_health: std::collections::BTreeMap<String, firemage_mount_types::VmMountStatus>,
    expanded: bool,
    ontoggle: EventHandler<()>,
    onedit: EventHandler<Value>,
    ondelete: EventHandler<Value>,
    onchanged: EventHandler<()>,
    diagnostics: std::collections::BTreeMap<String, Vec<firemage_mount_types::MountDiagnostics>>,
    diagnostic_errors: std::collections::BTreeMap<String, String>,
) -> Element {
    let pagination = firemage_webui_component_controls::use_pagination(text(&row, "id"));
    let id = text(&row, "id");
    let name = text(&row, "name");
    let source = source_label(&row["source"]);
    let labels = row["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(
            |attachment| match health.get(attachment["vm_id"].as_str().unwrap_or_default()) {
                Some(Ok(view)) => firemage_webui_component_mounts::sync_label_with_activity(
                    Some(view),
                    view.mounts.iter().find(|mount| mount.mount_id == id),
                    diagnostics
                        .get(&text(attachment, "vm_id"))
                        .and_then(|values| values.iter().find(|value| value.mount_id == id))
                        .and_then(|value| value.current.activity.as_ref()),
                ),
                Some(Err(_)) => "Unavailable",
                None => "Loading…",
            },
        )
        .collect::<Vec<_>>();
    let label = [
        "Needs attention",
        "Unavailable",
        "Stale",
        "Reconnecting",
        "Retrying",
        "Pending",
        "Syncing",
        "Suspended",
        "Loading…",
        "Ready",
        "Idle",
    ]
    .into_iter()
    .find(|label| labels.contains(label))
    .unwrap_or("Idle");
    let has_issues = row["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|attachment| {
            diagnostic_errors.contains_key(&text(attachment, "vm_id"))
                || diagnostics
                    .get(&text(attachment, "vm_id"))
                    .and_then(|values| values.iter().find(|value| value.mount_id == id))
                    .is_some_and(|value| {
                        firemage_webui_component_mounts::is_issue_active(Some(value))
                    })
        })
        || matches!(
            label,
            "Needs attention" | "Unavailable" | "Stale" | "Reconnecting" | "Retrying"
        );
    rsx! {
        tr {class:if expanded {"vm-row selected"}else{"vm-row"},
            td {strong {"{name}"}}
            td {class:"mono","{source}"}
            td {if row["conflict_policy"]=="vm-wins" {"VM"}else{"Host"}}
            td {r#"{row["attachments"].as_array().map(Vec::len).unwrap_or(0)}"#}
            td { firemage_webui_component_mounts::MountStatus { label, issues: has_issues } }
            td { RowDisclosure { class: "mount-chevron", open: expanded,
                label: "Toggle {name} details", onclick: move |_| ontoggle.call(()) } }
        }
        if expanded {
            tr {class:"mount-detail-row",td {colspan:"6",
                section {class:"mount-detail",
                    if row["source"]["kind"] == "s3" { firemage_webui_component_controls::ConnectionDetails { value: serde_json::from_value(row["source"]["connection"].clone()).ok() } }
                    Grants {row:row.clone(),onchanged,
                        button {onclick:{let row=row.clone();move |_|onedit.call(row.clone())},"Edit"}
                        button {class:"danger subtle",onclick:{let row=row.clone();move |_|ondelete.call(row.clone())},"Delete"}
                    }
                    h3 {"Attached VMs"}
                    if row["attachments"].as_array().is_none_or(Vec::is_empty){p {class:"muted","No VM attachments."}}
                    else {
                        table { thead { tr { th { "VM" } th { "Destination" } th { "Last sync" } th { "Status" } } }
                            tbody { for attachment in pagination.slice(row["attachments"].as_array().map(Vec::as_slice).unwrap_or_default()) {
                                { let vm = text(attachment, "vm_id");
                                  let view = health.get(&vm).and_then(|value|value.as_ref().ok());
                                  let binding = view.or_else(|| retained_health.get(&vm)).and_then(|view|view.mounts.iter().find(|value|value.mount_id == id));
                                  let details = diagnostics.get(&vm).and_then(|values|values.iter().find(|value|value.mount_id == id)).cloned();
                                  let status = firemage_webui_component_mounts::sync_label_with_activity(view, binding, details.as_ref().and_then(|value|value.current.activity.as_ref()));
                                  let mut errors = Vec::new();
                                  for error in [binding.and_then(|value|value.error.as_ref().map(|error|error.message.as_str())), health.get(&vm).and_then(|value|value.as_ref().err().map(String::as_str)), diagnostic_errors.get(&vm).map(String::as_str)].into_iter().flatten() {
                                      if !errors.contains(&error) { errors.push(error); }
                                  }
                                  let has_error = !errors.is_empty();
                                  let error = has_error.then(||errors.join(" "));
                                  rsx! {
                                    tr { key: "{vm}", td { Link { to: format!("/vms/{vm}/storage/mounts"), class: "mono small", "{vm}" } }
                                        td { class: "mono small", {text(attachment, "guest_path")} }
                                        td { class: "small", "{firemage_webui_component_mounts::last_sync(binding.and_then(|row|row.completed_at_ms))}" }
                                        td { firemage_webui_component_mounts::MountStatus { label: status, issues: has_error || firemage_webui_component_mounts::is_issue_status(status) || firemage_webui_component_mounts::is_issue_active(details.as_ref()) } }
                                    }
                                    tr { td { colspan: 4,
                                        dl { class: "mount-details-grid", dt { "Direction" } dd { {text(attachment, "direction")} } }
                                        firemage_webui_component_mounts::Diagnostics { value: details, binding_error: error }
                                        firemage_webui_component_mounts::RetryMount { vm_id: vm.clone(), mount_id: id.clone(), binding: binding.cloned(), disabled: view.is_none_or(|view| view.availability != firemage_mount_types::MountStatusAvailability::Current || view.phase == firemage_mount_types::MountRunPhase::Suspended), onchanged }
                                    } }
                                  }
                                }
                            } }
                        }
                        firemage_webui_component_controls::Pager { pagination, total: row["attachments"].as_array().map_or(0, Vec::len), label: "Attached VM pages" }
                    }
                }
            }}
        }
    }
}
