use crate::model::{Draft, string};
use dioxus::prelude::*;
use serde_json::{Value, json};

pub fn new_rule() -> Value {
    json!({"action":"allow", "transport":"tcp", "destination":{"kind":"host", "host":""},
        "ports":{"first":443,"last":443}, "connection":{"route":{"mode":"direct"}}})
}

pub fn serialize(value: &Value) -> Result<Value, String> {
    let mut row = value.clone();
    for key in ["first", "last"] {
        let port = string(&row["ports"], key)
            .parse::<u16>()
            .map_err(|_| "SOCKS ports must be between 1 and 65535.")?;
        row["ports"][key] = json!(port);
    }
    if row["action"] == "deny" {
        for key in ["connection", "allowed_ips"] {
            row.as_object_mut()
                .ok_or("SOCKS rule must be an object")?
                .remove(key);
        }
    } else {
        row["allowed_ips"] = json!(
            string(value, "allowed_ips")
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
        );
    }
    let parsed: firemage_wire::SocksRule =
        serde_json::from_value(row.clone()).map_err(|error| error.to_string())?;
    parsed.validate().map_err(|error| error.to_string())?;
    Ok(row)
}

#[component]
pub fn SocksRules(draft: Signal<Draft>) -> Element {
    rsx! {
        for index in 0..draft.read().socks.len() {
            SocksRule { key: "socks-{index}", draft, index }
        }
    }
}

#[component]
fn SocksRule(mut draft: Signal<Draft>, index: usize) -> Element {
    let rule = draft.read().socks[index].clone();
    let destination = rule["destination"]["kind"].as_str().unwrap_or("host");
    let field = if destination == "network" {
        "cidr"
    } else {
        "host"
    };
    let number = index + 1;
    rsx! {
        fieldset { class: "egress-rule",
            legend { "SOCKS rule {number}" }
            div { class: "heading compact egress-rule-heading",
                h4 { "Match destinations" }
                crate::rule_actions::RuleActions { draft, index, socks: true }
            }
            div { class: "heading compact",
                div { class: "radio-group",
                    for (action, label) in [("allow", "Allow"), ("deny", "Deny")] {
                        label {
                            input { r#type: "radio", name: "socks-{index}-action", checked: string(&rule,"action") == action,
                                onchange: move |_| draft.write().socks[index]["action"] = json!(action) }
                            "{label}"
                        }
                    }
                }
                div { class: "radio-group",
                    for (transport, label) in [("tcp", "TCP"), ("udp", "UDP")] {
                        label {
                            input { r#type: "radio", name: "socks-{index}-transport", checked: string(&rule,"transport") == transport,
                                onchange: move |_| draft.write().socks[index]["transport"] = json!(transport) }
                            "{label}"
                        }
                    }
                }
            }
            div { class: if rule["action"] == "deny" { "egress-rule-layout deny" } else { "egress-rule-layout" },
                div { class: "egress-match-fields",
                    div { class: "form-grid egress-rule-grid",
                        label { class: "field", r#for: "socks-{index}-destination-kind", span { "Destination type" }
                            select { id: "socks-{index}-destination-kind", value: destination,
                                onchange: move |event| { let kind = event.value(); draft.write().socks[index]["destination"] = if kind == "network" { json!({"kind":kind,"cidr":""}) } else { json!({"kind":kind,"host":""}) }; },
                                option { value: "host", selected: destination == "host", "Hostname" } option { value: "network", selected: destination == "network", "IP network" }
                            }
                        }
                        label { class: "field", r#for: "socks-{index}-destination", span { if destination == "network" { "Destination CIDR" } else { "Hostname or *.domain" } }
                            input { id: "socks-{index}-destination", value: string(&rule["destination"],field), oninput: move |event| draft.write().socks[index]["destination"][field] = json!(event.value()) }
                        }
                        for (key, label) in [("first","First port"),("last","Last port")] {
                            label { class: "field", r#for: "socks-{index}-{key}", span { "{label}" }
                                input { id: "socks-{index}-{key}", r#type: "number", min: 1, max: 65535, value: string(&rule["ports"],key), oninput: move |event| draft.write().socks[index]["ports"][key] = json!(event.value()) }
                            }
                        }
                    }
                }
                if rule["action"] != "deny" {
                    div { class: "egress-connection-fields",
                        h4 { class: "egress-field-group", "Connection" }
                        crate::upstream::Upstream { draft, index, socks: true }
                        label { class: "field", r#for: "socks-{index}-allowed-ips", span { "Allowed destination CIDRs" }
                            input { id: "socks-{index}-allowed-ips", placeholder: "Optional, comma-separated", value: string(&rule,"allowed_ips"), oninput: move |event| draft.write().socks[index]["allowed_ips"] = json!(event.value()) }
                        }
                    }
                }
            }
        }
    }
}
