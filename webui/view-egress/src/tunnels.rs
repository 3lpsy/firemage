use crate::{
    fields::RuleField,
    model::{self, Draft, string},
};
use dioxus::prelude::*;
use firemage_webui_provider_api::{encode, get};

#[component]
pub fn Tunnels(mut draft: Signal<Draft>) -> Element {
    let owner = use_context::<crate::upstream::Controls>().owner;
    let grants = use_resource(move || {
        let path = format!("/v1/egress/unix-grants?owner={}", encode(&owner));
        async move { get(&path).await }
    });
    rsx! {
        for index in 0..draft.read().tunnels.len() {
            fieldset { class: "egress-rule", key: "tunnel-{index}",
                legend { "TCP tunnel {index + 1}" }
                div { class: "heading compact",
                    span { class: "small muted", "Fixed destination" }
                    button { r#type: "button", class: "danger subtle", "aria-label": "Remove TCP tunnel {index + 1}",
                        onclick: move |_| { draft.write().tunnels.remove(index); }, "Remove"
                    }
                }
                div { class: "egress-rule-layout",
                    div { class: "egress-match-fields",
                        h4 { class: "egress-field-group", "Destination" }
                        div { class: "form-grid egress-rule-grid",
                            RuleField { draft, index, tunnel: true, name: "name", label: "Tunnel name", placeholder: "database" }
                            RuleField { draft, index, tunnel: true, name: "listen_port", label: "Guest-facing port", kind: "number" }
                            label { class: "field egress-tunnel-type", r#for: "egress-tunnel-{index}-destination",
                                span { "Destination type" }
                                select { id: "egress-tunnel-{index}-destination",
                                    value: if model::is_unix(&draft.read().tunnels[index]) { "unix" } else { "tcp" },
                                    onchange: move |event| model::set_destination(&mut draft.write().tunnels[index], event.value() == "unix"),
                                    option { value: "tcp", selected: !model::is_unix(&draft.read().tunnels[index]), "TCP host" }
                                    option { value: "unix", selected: model::is_unix(&draft.read().tunnels[index]), "Host Unix socket" }
                                }
                            }
                            if model::is_unix(&draft.read().tunnels[index]) {
                                crate::unix_grants::GrantSelect {
                                    id: format!("egress-tunnel-{index}-target_unix"),
                                    selected: string(&draft.read().tunnels[index], "target_unix"),
                                    options: grants,
                                    onchange: move |name| draft.write().tunnels[index]["target_unix"] = serde_json::json!(name),
                                }
                            } else {
                                RuleField { draft, index, tunnel: true, name: "target_host", label: "Destination host", placeholder: "db.example.com" }
                                RuleField { draft, index, tunnel: true, name: "target_port", label: "Destination port", kind: "number" }
                            }
                        }
                    }
                    div { class: "egress-connection-fields egress-tunnel-connection",
                        h4 { class: "egress-field-group", "Connection" }
                        if model::is_unix(&draft.read().tunnels[index]) {
                            p { class: "small", "Direct to the approved host socket." }
                            p { class: "small muted", "Guest clients still use TCP. Socket grants are configured on the host; policy changes apply to running VMs." }
                        } else {
                            crate::upstream::Upstream { draft, index, tunnel: true }
                            div { class: "egress-cidr-field",
                                RuleField { draft, index, tunnel: true, name: "allowed_ips", label: "Destination CIDRs", placeholder: "Optional" }
                            }
                        }
                    }
                }
            }
        }
    }
}
