use dioxus::prelude::*;
use serde_json::{Value, json};

/// Typed nested controls preserve omitted members until the administrator changes them.
#[component]
pub(crate) fn ValueField(
    id: String,
    name: String,
    value: Value,
    template: Value,
    onchange: EventHandler<Value>,
    #[props(default)] disabled: bool,
) -> Element {
    let shown = if value.is_null() {
        template.clone()
    } else {
        value.clone()
    };
    let choices: &[&str] = match name.as_str() {
        "log_format" => &["text", "json"],
        "modes" => &["tcp", "udp", "tls-passthrough", "tls-stream", "http"],
        _ => &[],
    };
    if let Some(object) = shown.as_object() {
        let mut keys: Vec<_> = object.keys().cloned().collect();
        if let Some(defaults) = template.as_object() {
            keys.extend(defaults.keys().cloned());
        }
        keys.sort();
        keys.dedup();
        return rsx! { div { class: "form-grid",
            for key in keys {
                div { class: "field", key: "{key}",
                    label { r#for: "{id}-{key}", "{key.replace('_', \" \")}" }
                    ValueField {
                        id: format!("{id}-{key}"), name: key.clone(),
                        value: value.get(&key).cloned().unwrap_or(Value::Null),
                        template: template.get(&key).cloned().unwrap_or_else(|| object[&key].clone()),
                        disabled,
                        onchange: {
                            let value = value.clone();
                            let key = key.clone();
                            move |next| { let mut result = if value.is_object() { value.clone() } else { json!({}) }; result[&key] = next; onchange.call(result); }
                        },
                    }
                    if !disabled {
                        span { class: "small muted", if value.get(&key).is_none() { "Omitted" } else { "Explicit" } }
                        button { r#type: "button", disabled: value.get(&key).is_none(), onclick: {
                            let value = value.clone(); let key = key.clone();
                            move |_| { let mut next = value.clone(); if let Some(fields) = next.as_object_mut() { fields.remove(&key); } onchange.call(next); }
                        }, "Use default" }
                        if value.get(&key).is_none() && !template[&key].is_null() {
                            button { r#type: "button", onclick: {
                                let value = value.clone(); let key = key.clone(); let default = template[&key].clone();
                                move |_| { let mut next = if value.is_object() { value.clone() } else { json!({}) }; next[&key] = default.clone(); onchange.call(next); }
                            }, "Set explicit value" }
                        }
                    }
                }
            }
        }};
    }
    if let Some(items) = shown.as_array() {
        let prototype = match name.as_str() {
            "grants" => {
                json!({"addresses":[],"ports":[],"modes":[],"owners":[],"allow_public":false,"allow_privileged":false,"allow_insecure_tls":false,"allow_udp":false})
            }
            "ports" => json!({"first":1024,"last":65535}),
            "modes" => json!("tcp"),
            _ => json!(""),
        };
        return rsx! { div { class: "config-list",
            for (index, item) in items.iter().enumerate() {
                div { class: "field", key: "{index}",
                    ValueField { id: format!("{id}-{index}"), name: name.clone(), value: item.clone(), template: prototype.clone(), disabled,
                        onchange: { let items = items.clone(); move |next| { let mut items = items.clone(); items[index] = next; onchange.call(json!(items)); } },
                    }
                    button { r#type: "button", disabled, onclick: { let items = items.clone(); move |_| { let mut items = items.clone(); items.remove(index); onchange.call(json!(items)); } }, "Remove" }
                }
            }
            button { r#type: "button", disabled, onclick: { let items = items.clone(); move |_| { let mut items = items.clone(); items.push(prototype.clone()); onchange.call(json!(items)); } }, "Add {name.replace('_', \" \")}" }
        }};
    }
    if shown.is_boolean() {
        return rsx! { select { id, disabled, value: shown.as_bool().unwrap_or(false).to_string(), onchange: move |event| onchange.call(json!(event.value() == "true")), option { value: "false", selected: shown == false, "Disabled" } option { value: "true", selected: shown == true, "Enabled" } } };
    }
    if !choices.is_empty() {
        return rsx! { select { id, disabled, value: shown.as_str().unwrap_or_default(), onchange: move |event| onchange.call(json!(event.value())), for choice in choices { option { value: *choice, selected: shown.as_str() == Some(*choice), "{choice}" } } } };
    }
    if template.is_number()
        || shown.is_number()
        || matches!(name.as_str(), "worker_uid" | "worker_gid")
    {
        let invalid = !value.is_null() && !value.is_u64();
        let content = if value.is_null() {
            String::new()
        } else if let Some(text) = value.as_str() {
            text.to_owned()
        } else {
            value.to_string()
        };
        return rsx! {
            input { id, r#type: "text", inputmode: "numeric", disabled, value: content, placeholder: if template.is_number() { template.to_string() } else { String::new() },
                "aria-invalid": invalid.to_string(),
                oninput: move |event| onchange.call(event.value().parse::<i64>().ok().filter(|number| *number >= 0).map_or_else(|| json!(event.value()), |number| json!(number)))
            }
            if invalid { span { class: "error", role: "alert", "Enter a whole number from 0 to 9223372036854775807." } }
        };
    }
    rsx! { input { id, r#type: "text", disabled, value: value.as_str().unwrap_or_default(), placeholder: template.as_str().unwrap_or_default(), onchange: move |event| onchange.call(json!(event.value())) } }
}
