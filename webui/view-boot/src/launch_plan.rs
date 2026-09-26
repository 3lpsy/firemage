use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource, Icon, Info, Notice};
use firemage_webui_provider_api::{get, pretty};
use serde_json::Value;

/// Numbered Firecracker API calls as one mono block: `1. PUT /path` then pretty JSON.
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
/// Shell-style command line; arguments with spaces or placeholders are single-quoted.
fn command_text(command: &Value) -> String {
    command
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|arg| {
            if arg.contains([' ', '<', '>']) {
                format!("'{arg}'")
            } else {
                arg.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[component]
pub fn LaunchPlan(id: String) -> Element {
    let mut plan = use_resource(move || {
        let id = id.clone();
        async move { get(&format!("/v1/vms/{id}/launch-plan")).await }
    });
    let loaded = plan.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();
    rsx! {
        div { class: "egress-section",
            div { class: "heading compact vm-tab-heading",
                h3 { "Resolved Firecracker configuration"
                    Info { title: "Resolved configuration",
                        p { "The process command line and the API requests Firemage applies, in order, on the next start. They are resolved from this definition and the server configuration; viewing them creates nothing on the host." }
                        p { "Seed disk contents and secret values are never shown. The seed manifest names assets and secrets by reference." }
                    }
                }
                div { class: "actions",
                    button { class: "icon-button", r#type: "button", title: "Refresh resolved configuration", "aria-label": "Refresh resolved configuration", onclick: move |_| plan.restart(), Icon { name: "refresh" } }
                    if let Some(value) = loaded.as_ref() {
                        CopyButton { source: CopySource::Text(format!("{}\n\n{}", command_text(&value["command"]), calls_text(&value["calls"]))), label: "Copy resolved configuration" }
                    }
                }
            }
        }
        match plan.read().as_ref() {
            Some(Ok(value)) => rsx! {
                p { class: "small muted", "Launch command" }
                if value["command"].as_array().is_some_and(Vec::is_empty) {
                    p { class: "small muted", "Attached to an external Firecracker socket; no process is launched." }
                } else {
                    pre { class: "console mono", id: "boot-launch-command", "{command_text(&value[\"command\"])}" }
                }
                p { class: "small muted", "API requests" }
                pre { class: "console mono", id: "boot-launch-calls", "{calls_text(&value[\"calls\"])}" }
                p { class: "small muted", "Seed disk" }
                if value["seed"].as_array().is_some_and(Vec::is_empty) {
                    p { class: "small muted", "No seed disk is attached." }
                }
                for entry in value["seed"].as_array().into_iter().flatten() {
                    div { class: "egress-summary-rule",
                        strong { class: "mono", r#"{entry["path"].as_str().unwrap_or_default()}"# }
                        span { class: "small muted", {format!("{} · {:04o} · {}", entry["destination"].as_str().unwrap_or("kept on seed disk"), entry["mode"].as_u64().unwrap_or(0), entry["source"].as_str().unwrap_or_default())} }
                    }
                }
            },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
            None => rsx! { p { class: "muted", "Resolving configuration…" } },
        }
    }
}
