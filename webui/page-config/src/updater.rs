use dioxus::prelude::*;
use firemage_webui_provider_api::text;
use serde_json::{Value, json};

#[component]
pub(crate) fn UpdaterField(
    value: Value,
    template: Value,
    fingerprint: String,
    disabled: bool,
    onchange: EventHandler<Value>,
) -> Element {
    let outbound = value
        .get("outbound")
        .unwrap_or(&template["outbound"])
        .clone();
    rsx! {
        div { class: "field",
            label { r#for: "updater-enabled", "Manual updates" }
            crate::value::ValueField { id: "updater-enabled", name: "enabled", value: value["enabled"].clone(), template: template["enabled"].clone(), disabled,
                onchange: { let value = value.clone(); move |enabled| { let mut next = value.clone(); next["enabled"] = enabled; onchange.call(next); } }
            }
        }
        for (name,label) in [("manifest_url","Manifest URL"),("artifact_url_template","Artifact URL template"),("releases_url","Release notes fallback URL")] {
            div { class: "field", key: "{name}",
                label { r#for: "updater-{name}", "{label}" }
                input { id: "updater-{name}", disabled, value: value[name].as_str().or_else(|| template[name].as_str()).unwrap_or_default(),
                    oninput: { let value = value.clone(); move |event| { let mut next = value.clone(); next[name] = json!(event.value()); onchange.call(next); } }
                }
            }
        }
        p { class: "small muted", "Template placeholders: {{version}} and {{artifact}}." }
        crate::outbound::HostOutboundField { value: outbound.clone(), original_owner: text(&outbound,"owner"), disabled,
            id: "config-updater", description: "Routes update metadata, release notes and binary downloads.",
            onchange: { let value = value.clone(); move |outbound| { let mut next = value.clone(); next["outbound"] = outbound; onchange.call(next); } }
        }
        div { class: "field",
            label { "Signing key" }
            code { style: "overflow-wrap:anywhere", if fingerprint.is_empty() { "Not configured" } else { "{fingerprint}" } }
            span { class: "small muted", "Set in the host file. The API cannot change the signing key." }
        }
    }
}
