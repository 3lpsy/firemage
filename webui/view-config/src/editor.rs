use crate::{draft, outbound::HostOutboundField, secret::SecretField, value::ValueField};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::text;
use serde_json::{Value, json};

fn template(name: &str, active: &Value) -> serde_json::Result<Value> {
    Ok(match name {
        "service_map_policy" => {
            serde_json::to_value(firemage_svcmap::ServiceMapHostPolicy::default())?
        }
        "oidc_outbound" => json!({"connection":{"route":{"mode":"direct"}}}),
        "network_pcap_full" => json!(false),
        "session_ttl"
        | "session_max_lifetime"
        | "api_token_max_ttl"
        | "asset_max_bytes"
        | "snapshot_max_bytes"
        | "oci_cache_max_bytes"
        | "network_max_rows"
        | "network_pcap_max_bytes"
        | "serial_max_bytes"
        | "serial_max_segments"
        | "log_slow_query_ms"
        | "log_slow_outbound_ms" => {
            if active.is_number() {
                active.clone()
            } else {
                json!(0)
            }
        }
        "log_format" => json!("text"),
        _ if !active.is_null() => active.clone(),
        _ => json!(""),
    })
}

#[component]
pub(crate) fn Editor(config: Value, mut draft: Signal<String>, disabled: bool) -> Element {
    let mut error = use_signal(String::new);
    let values = match draft::server(&draft()) {
        Ok(value) => value,
        Err(_) => {
            return rsx! { Notice { message: "The draft contains invalid TOML. Open Server TOML to fix it; your text has been retained." } };
        }
    };
    let original = draft::server(&text(&config, "toml")).unwrap_or_default();
    let fields = config["fields"].as_array().cloned().unwrap_or_default();
    let groups = [
        "Browser access",
        "OIDC",
        "Updater",
        "Listener",
        "Runtime and storage",
        "VM isolation",
        "Managed networking",
        "Mounts and credentials",
        "Hardware and monitoring",
    ];
    rsx! {
        Notice { message: error() }
        for group in groups {
            details { class: "config-group", open: matches!(group, "Browser access" | "OIDC"), key: "{group}",
                summary { "{group}" }
                for field in fields.iter().filter(|field| text(field,"group") == group && !text(field,"name").contains('.')) {
                    {
                        let name = text(field,"name");
                        let value = values.get(&name).cloned().unwrap_or(Value::Null);
                        let active = config["effective"][&name].clone();
                        let Ok(default) = template(&name,&active) else { return rsx! { Notice { message: "Could not load the configuration defaults.".to_string() } }; };
                        let locked = text(field,"access") == "locked";
                        let sensitive = field["sensitive"].as_bool().unwrap_or(false);
                        let omitted = value.is_null();
                        let overridden = config["overrides"].as_array().is_some_and(|rows| rows.contains(&json!(name)));
                        let pending = config["restart_required"].as_array().is_some_and(|rows| rows.contains(&json!(name)));
                        let key = name.clone();
                        let change = EventHandler::new(move |value: Option<Value>| {
                            match draft::set(&draft(),&key,value) {
                                Ok(next) => { draft.set(next); error.set(String::new()); }
                                Err(message) => error.set(message),
                            }
                        });
                        rsx! {
                            div { class: "field config-field", key: "{name}",
                                if name != "updater" {
                                label { r#for: "config-{name}", "{text(field, \"label\")}" if let Some(unit) = field["unit"].as_str() { " ({unit})" } }
                                }
                                if sensitive {
                                    SecretField { value: value.clone(), original: original[&name].clone(), disabled: disabled || locked, onchange: change }
                                } else if locked && (value.is_object() || value.is_array() || active.is_object() || active.is_array()) {
                                    textarea { id: "config-{name}", disabled: true, value: serde_json::to_string_pretty(if omitted { &active } else { &value }).unwrap_or_default() }
                                } else if name == "updater" {
                                    crate::updater::UpdaterField { value: value.clone(), template: active.clone(), fingerprint: text(&config,"updater_key_fingerprint"), disabled, onchange: move |value| change.call(Some(value)) }
                                } else if name == "oidc_outbound" {
                                    HostOutboundField { value: value.clone(), original_owner: text(&original[&name], "owner"), disabled, onchange: move |value| change.call(Some(value)) }
                                } else {
                                    ValueField { id: format!("config-{name}"), name: name.clone(), value: if locked && omitted { active.clone() } else { value.clone() }, template: default.clone(), disabled: disabled || locked, onchange: move |value| change.call(Some(value)) }
                                }
                                if locked { span { class: "small muted", "Set in the host file" } }
                                else if !sensitive && name != "updater" {
                                    div { class: "actions",
                                        button { r#type: "button", disabled: disabled || omitted, onclick: move |_| change.call(None), "Use default" }
                                        if omitted { button { r#type: "button", disabled, onclick: move |_| change.call(Some(default.clone())), "Set explicit value" } }
                                    }
                                }
                                div { class: "small muted",
                                    if omitted { "Draft: omitted. " } else { "Draft: explicit. " }
                                    if overridden { "Overridden by CLI or environment. " }
                                    if pending { "Pending restart. " } else if field["restart_required"].as_bool().unwrap_or(false) { "Changes require restart. " }
                                    if !sensitive && !active.is_object() && !active.is_array() { if active.is_null() { "Active: runtime default" } else { "Active: {active}" } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Invalid numeric text remains in the shared draft and blocks form validation.
pub(crate) fn is_numeric_draft_invalid(source: &str, config: &Value) -> bool {
    fn is_invalid(value: &Value, template: &Value, name: &str) -> bool {
        if value.is_null() {
            return false;
        }
        if template.is_number() || matches!(name, "worker_uid" | "worker_gid") {
            return !value.is_u64();
        }
        if let Some(fields) = value.as_object() {
            return fields
                .iter()
                .any(|(name, value)| is_invalid(value, &template[name], name));
        }
        if let Some(rows) = value.as_array() {
            return rows.iter().any(|value| {
                is_invalid(
                    value,
                    &if name == "ports" {
                        json!({"first":0,"last":0})
                    } else {
                        json!({"ports":[]})
                    },
                    name,
                )
            });
        }
        false
    }
    let Ok(values) = draft::server(source) else {
        return false;
    };
    values.as_object().is_some_and(|fields| {
        fields.iter().any(
            |(name, value)| match template(name, &config["effective"][name]) {
                Ok(default) => is_invalid(value, &default, name),
                Err(_) => true,
            },
        )
    })
}
