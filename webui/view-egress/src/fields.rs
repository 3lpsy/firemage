use crate::model::{Draft, is_deny, string};
use dioxus::prelude::*;
use serde_json::json;

#[component]
pub fn RuleField(
    draft: Signal<Draft>,
    index: usize,
    name: &'static str,
    label: &'static str,
    #[props(default)] tunnel: bool,
    #[props(default = "text")] kind: &'static str,
    #[props(default)] placeholder: &'static str,
) -> Element {
    let value = {
        let draft = draft.read();
        let rows = if tunnel { &draft.tunnels } else { &draft.rules };
        rows.get(index)
            .map(|row| string(row, name))
            .unwrap_or_default()
    };
    let id = format!(
        "egress-{}-{index}-{name}",
        if tunnel { "tunnel" } else { "rule" }
    );
    rsx! {
        label { class: "field", r#for: "{id}",
            span { "{label}" }
            input { id, r#type: kind, value, placeholder,
                oninput: move |event| {
                    let mut draft = draft.write();
                    let rows = if tunnel { &mut draft.tunnels } else { &mut draft.rules };
                    if let Some(row) = rows.get_mut(index) { row[name] = json!(event.value()); }
                }
            }
        }
    }
}

#[component]
pub fn HttpRules(mut draft: Signal<Draft>) -> Element {
    rsx! {
        for index in 0..draft.read().rules.len() {
            fieldset { class: "egress-rule", key: "http-{index}",
                legend { "HTTP rule {index + 1}" }
                div { class: "heading compact egress-rule-heading",
                    h4 { "Match requests" }
                    crate::rule_actions::RuleActions { draft, index }
                }
                div { class: "heading compact",
                    div { class: "radio-group",
                        for (action, label) in [("allow", "Allow"), ("deny", "Deny")] {
                            label {
                                input { r#type: "radio", name: "egress-rule-{index}-action",
                                    checked: is_deny(&draft.read().rules[index]) == (action == "deny"),
                                    onchange: move |_| { draft.write().rules[index]["action"] = json!(action); }
                                }
                                "{label}"
                            }
                        }
                    }
                    div { class: "radio-group",
                        for (scheme, label) in [("any", "HTTP and HTTPS"), ("https", "HTTPS only"), ("http", "HTTP only")] {
                            label {
                                input { r#type: "radio", name: "egress-rule-{index}-scheme",
                                    checked: draft.read().rules[index]["scheme"].as_str().unwrap_or("any") == scheme,
                                    onchange: move |_| { draft.write().rules[index]["scheme"] = json!(scheme); }
                                }
                                "{label}"
                            }
                        }
                    }
                }
                div { class: if is_deny(&draft.read().rules[index]) { "egress-rule-layout deny" } else { "egress-rule-layout" },
                    div { class: "egress-match-fields",
                        div { class: "form-grid egress-rule-grid",
                            RuleField { draft, index, name: "host", label: "Host, * wildcards", placeholder: "*.example.com" }
                            RuleField { draft, index, name: "port", label: "Port", kind: "number", placeholder: "Scheme default" }
                            RuleField { draft, index, name: "path_prefix", label: "Path prefix", placeholder: "/" }
                            RuleField { draft, index, name: "methods", label: "Methods", placeholder: "All methods, wildcards like P*" }
                        }
                    }
                    if !is_deny(&draft.read().rules[index]) {
                        div { class: "egress-connection-fields",
                            h4 { class: "egress-field-group", "Connection" }
                            crate::upstream::Upstream { draft, index }
                            RuleField { draft, index, name: "timeout_secs", label: "Request timeout (seconds)", kind: "number", placeholder: "120" }
                            div { class: "egress-cidr-field",
                                RuleField { draft, index, name: "allowed_ips", label: "Allowed destination CIDRs", placeholder: "Optional" }
                            }
                            crate::websocket::WebSocket { draft, index }
                            crate::client_identity::ClientIdentity { draft, index }
                        }
                    }
                }
                if !is_deny(&draft.read().rules[index]) {
                    crate::injection::Injection { draft, index }
                }
            }
        }
    }
}
