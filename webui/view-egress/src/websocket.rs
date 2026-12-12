use crate::model::{Draft, string};
use dioxus::prelude::*;
use firemage_webui_component_controls::Info;
use firemage_wire::{DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS, WEBSOCKET_IDLE_TIMEOUT_SECS};
use serde_json::{Value, json};

pub fn is_enabled(rule: &Value) -> bool {
    rule["websocket"].is_object() && rule["_websocket_disabled"] != true
}

#[component]
pub fn WebSocket(mut draft: Signal<Draft>, index: usize) -> Element {
    let rule = &draft.read().rules[index];
    let enabled = is_enabled(rule);
    let idle = if rule["websocket"]["idle_timeout_secs"].is_null() {
        DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS.to_string()
    } else {
        string(&rule["websocket"], "idle_timeout_secs")
    };
    rsx! {
        div { class: "egress-websocket",
            div { class: "switch-row",
                span { class: "egress-websocket-label",
                    label { r#for: "egress-rule-{index}-websocket", "Allow WebSockets" }
                    Info { title: "WebSocket connections",
                        p { "Allows HTTP/1.1 WebSocket upgrades after this rule matches. Uses the selected upstream and destination restrictions. Methods must allow GET. Messages are not inspected." }
                        p { "Idle timeout closes a connection with no traffic. VM stop or policy changes close existing connections." }
                    }
                }
                input { id: "egress-rule-{index}-websocket", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: enabled,
                    onchange: move |event| {
                        let mut draft = draft.write();
                        let rule = &mut draft.rules[index];
                        rule["_websocket_disabled"] = json!(!event.checked());
                        if event.checked() && !rule["websocket"].is_object() {
                            rule["websocket"] = json!({"idle_timeout_secs":DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS});
                        }
                    }
                }
            }
            if enabled {
                p { class: "small muted", "Uses this rule's upstream and destination restrictions." }
                label { class: "egress-websocket-idle", r#for: "egress-rule-{index}-websocket-idle",
                    span { "Idle timeout (seconds)" }
                    input { id: "egress-rule-{index}-websocket-idle", r#type: "number", min: "10", max: "86400", value: idle,
                        oninput: move |event| { draft.write().rules[index]["websocket"]["idle_timeout_secs"] = json!(event.value()); }
                    }
                }
            }
        }
    }
}

pub fn clean(rule: &mut Value) -> Result<(), String> {
    let enabled = is_enabled(rule);
    rule.as_object_mut()
        .ok_or("HTTP rule must be an object")?
        .remove("_websocket_disabled");
    if !enabled {
        rule.as_object_mut()
            .ok_or("HTTP rule must be an object")?
            .remove("websocket");
        return Ok(());
    }
    let text = string(&rule["websocket"], "idle_timeout_secs");
    let seconds = if text.is_empty() {
        DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS
    } else {
        text.parse::<u32>().map_err(|_| {
            "WebSocket idle timeout must be between 10 and 86400 seconds.".to_owned()
        })?
    };
    if !WEBSOCKET_IDLE_TIMEOUT_SECS.contains(&seconds) {
        return Err("WebSocket idle timeout must be between 10 and 86400 seconds.".into());
    }
    rule["websocket"]["idle_timeout_secs"] = json!(seconds);
    Ok(())
}
