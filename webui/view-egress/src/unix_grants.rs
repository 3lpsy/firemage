use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_api::text;
use serde_json::Value;

pub fn status_label(status: &Value) -> &'static str {
    match status.as_str() {
        Some("present") => "Socket present",
        Some("missing") => "Socket missing",
        _ => "Unavailable",
    }
}

#[component]
pub fn GrantSelect(
    id: String,
    selected: String,
    mut options: Resource<Result<Value, String>>,
    onchange: EventHandler<String>,
) -> Element {
    let rows = options
        .read()
        .as_ref()
        .and_then(|v| v.as_ref().ok())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let loaded = options.read().as_ref().is_some_and(Result::is_ok);
    let found = rows.iter().any(|row| text(row, "name") == selected);
    rsx! {
        div { class: "field egress-unix-grant",
            div { class: "secret-field-label",
                label { r#for: "{id}", "Host socket grant" }
                button { r#type: "button", class: "secret-field-action", title: "Refresh host socket grants", "aria-label": "Refresh host socket grants",
                    onclick: move |_| options.restart(), Icon { name: "refresh", size: 15 }
                }
            }
            firemage_webui_component_controls::ResourceSelect { id: id.clone(), disabled: !loaded, value: selected.clone(), unavailable_disabled: true,
                placeholder: "Choose a host socket",
                options: rows.iter().map(|row| (text(row, "name"), format!("{} · {}", text(row, "name"), status_label(&row["status"])))).collect(),
                onchange,
            }
            if !loaded && options.read().is_none() { span { class: "small muted", role: "status", "Loading host sockets…" } }
            if loaded && rows.is_empty() { span { class: "small muted", "No host socket grants are available for this policy owner." } }
            if loaded && !selected.is_empty() && !found { span { class: "small muted", "This grant is no longer available. Choose another destination or remove the tunnel." } }
            if let Some(row) = rows.iter().find(|row| text(row, "name") == selected) {
                span { class: "small muted",
                    match row["status"].as_str() {
                        Some("present") => "Socket present. The host service is checked when a client connects.",
                        Some("missing") => "The socket is missing. Clients can connect after the host service starts.",
                        _ => "The host socket is unavailable. Check its host configuration.",
                    }
                }
            }
            if let Some(Err(error)) = options.read().as_ref() { Notice { message: error.clone() } }
        }
    }
}
