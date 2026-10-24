use dioxus::prelude::*;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_component_controls::{
    CopyButton, CopySource, Icon, Info, Notice, Pager, use_pagination,
};
use firemage_webui_provider_api::{get, pretty};
use firemage_webui_routes::BootTab;
use serde_json::Value;

/// Copy all numbered requests with their JSON bodies in launch order.
fn calls_text(calls: &Value) -> String {
    calls
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, call)| {
            format!(
                "{}. {} {}\n{}\n",
                index + 1,
                call["method"].as_str().unwrap_or_default(),
                call["path"].as_str().unwrap_or_default(),
                pretty(&call["body"])
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
/// Quote each launch argument so copying the command preserves its bytes in a shell.
fn command_text(command: &Value) -> String {
    command
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&byte))
            {
                arg.to_owned()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "tests/launch_plan_tests.rs"]
mod tests;

#[component]
pub fn LaunchPlan(id: String, vm: Value, tab: BootTab) -> Element {
    let pagination = use_pagination(id.clone());
    let mut plan = use_resource(move || {
        let id = id.clone();
        async move { get(&format!("/v1/vms/{id}/launch-plan")).await }
    });
    let loaded = plan.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();
    rsx! {
        div { class: "egress-section",
            div { class: "heading compact vm-tab-heading",
                h3 { if tab == BootTab::SeedDisk { "Seed Disk" } else { "Resolved configuration" }
                    Info { title: "Resolved configuration",
                        p { "The process command line and the API requests Firemage applies, in order, on the next start. They are resolved from this definition and the server configuration; viewing them creates nothing on the host." }
                        p { "Seed disk contents and secret values are never shown. The seed manifest names assets and secrets by reference." }
                    }
                }
                div { class: "actions",
                    button { class: "icon-button", r#type: "button", title: "Refresh resolved configuration", "aria-label": "Refresh resolved configuration", onclick: move |_| plan.restart(), Icon { name: "refresh" } }
                    if tab == BootTab::Configuration && let Some(value) = loaded.as_ref() {
                        CopyButton { source: CopySource::Text(format!("{}\n\n{}", command_text(&value["command"]), calls_text(&value["calls"]))), label: "Copy resolved configuration" }
                    }
                }
            }
        }
        match plan.read().as_ref() {
            Some(Ok(value)) => rsx! {
                if tab == BootTab::Configuration {
                p { class: "small muted", "Launch command" }
                if value["command"].as_array().is_some_and(Vec::is_empty) {
                    p { class: "small muted", "Attached to an external Firecracker socket; no process is launched." }
                } else {
                    CodeView { id: "boot-launch-command", source: command_text(&value["command"]), syntax: Syntax::Shell }
                }
                crate::guest_agent::GuestAgent { spec: vm["spec"].clone(), id: vm["id"].as_str().unwrap_or_default().to_owned() }
                section {
                    h4 { "Memory Management" }
                    if let Some(call) = value["calls"].as_array().and_then(|calls| calls.iter().find(|call| call["path"] == "/balloon")) {
                        CodeView { id: "boot-memory-management", source: pretty(&call["body"]), syntax: Syntax::Json }
                    } else { p { "Return unused memory to host: Disabled" } }
                }
                p { class: "small muted", "API requests" }
                div { id: "boot-launch-calls",
                    for (index, call) in value["calls"].as_array().into_iter().flatten().enumerate() {
                        h4 { class: "mono", "{index + 1}. {call[\"method\"].as_str().unwrap_or_default()} {call[\"path\"].as_str().unwrap_or_default()}" }
                        CodeView { id: "boot-launch-call-{index}", source: pretty(&call["body"]), syntax: Syntax::Json }
                    }
                }
                } else {
                if value["seed"].as_array().is_some_and(Vec::is_empty) {
                    p { class: "small muted", "No seed disk is attached." }
                } else {
                    div { class: "table-scroll",
                        table { class: "compact-table seed-disk-table",
                            thead { tr { th { "Seed path" } th { "Guest destination" } th { "Mode" } th { "Source" } } }
                            tbody { for entry in pagination.slice(value["seed"].as_array().map_or(&[][..], Vec::as_slice)) {
                                tr { td { code { r#"{entry["path"].as_str().unwrap_or_default()}"# } }
                                    td { code { {entry["destination"].as_str().unwrap_or("Kept on seed disk")} } }
                                    td { code { {format!("{:04o}", entry["mode"].as_u64().unwrap_or(0))} } }
                                    td { {entry["source"].as_str().unwrap_or_default()} }
                                }
                            } }
                        }
                        Pager { pagination, total: value["seed"].as_array().map_or(0, Vec::len), label: "Seed file pages" }
                    }
                }
                }
            },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
            None => rsx! { p { class: "muted", "Resolving configuration…" } },
        }
    }
}
