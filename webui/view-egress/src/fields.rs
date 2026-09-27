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
                    button { r#type: "button", class: "danger subtle", "aria-label": "Remove HTTP rule {index + 1}",
                        onclick: move |_| { draft.write().rules.remove(index); }, "Remove"
                    }
                }
                div { class: "form-grid egress-rule-grid",
                    RuleField { draft, index, name: "host", label: "Host, * wildcards", placeholder: "*.example.com" }
                    RuleField { draft, index, name: "port", label: "Port, scheme default when empty", kind: "number", placeholder: "443" }
                    RuleField { draft, index, name: "methods", label: "Methods, comma separated", placeholder: "All methods, wildcards like P*" }
                    RuleField { draft, index, name: "path_prefix", label: "Path prefix", placeholder: "/" }
                }
                if !is_deny(&draft.read().rules[index]) {
                    RuleField { draft, index, name: "allowed_ips", label: "Allowed destination CIDRs (optional)", placeholder: "Public IPs only when empty, unless an upstream proxy resolves the name" }
                    RuleField { draft, index, name: "timeout_secs", label: "Upstream timeout (s), 120 when empty", kind: "number", placeholder: "120" }
                    crate::injection::Injection { draft, index }
                }
            }
        }
    }
}

#[component]
pub fn Tunnels(mut draft: Signal<Draft>) -> Element {
    rsx! {
        for index in 0..draft.read().tunnels.len() {
            fieldset { class: "egress-rule", key: "tunnel-{index}",
                legend { "TCP tunnel {index + 1}" }
                div { class: "heading compact",
                    span { class: "small muted", "Fixed upstream destination" }
                    button { r#type: "button", class: "danger subtle", "aria-label": "Remove TCP tunnel {index + 1}",
                        onclick: move |_| { draft.write().tunnels.remove(index); }, "Remove"
                    }
                }
                div { class: "form-grid egress-rule-grid",
                    RuleField { draft, index, tunnel: true, name: "name", label: "Tunnel name", placeholder: "database" }
                    RuleField { draft, index, tunnel: true, name: "listen_port", label: "Guest-facing port", kind: "number" }
                    RuleField { draft, index, tunnel: true, name: "target_host", label: "Destination host", placeholder: "db.example.com" }
                    RuleField { draft, index, tunnel: true, name: "target_port", label: "Destination port", kind: "number" }
                }
                RuleField { draft, index, tunnel: true, name: "allowed_ips", label: "Destination CIDRs (optional)", placeholder: "Restrict resolved addresses" }
            }
        }
    }
}
