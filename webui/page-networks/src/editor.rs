use crate::{
    fields::{AddressFields, Input},
    model::{Draft, Families},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Info, Modal, Notice};
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn NetworkEditor(
    initial: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let original = initial["id"].as_str().map(str::to_owned);
    let editing = original.is_some();
    let stored = editing.then(|| text(&initial, "name"));
    let previous = stored.clone();
    let mut draft = use_signal(|| Draft::new(&initial));
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! {
        Modal { title: if editing { "Edit network" } else { "Create network" }, onclose: move |_| if !busy() { onclose.call(()); },
            form { class: "modal-form",
                onsubmit: move |event| {
                    event.prevent_default();
                    if busy() { return; }
                    let body = match draft().value(stored.as_deref()) {
                        Ok(value) => value,
                        Err(message) => { error.set(message); return; }
                    };
                    let path = original.as_ref()
                        .map(|id| format!("/v1/networks/{}", encode(id)))
                        .unwrap_or("/v1/networks".into());
                    busy.set(true);
                    error.set(String::new());
                    spawn(async move {
                        match request(if editing { "PUT" } else { "POST" }, &path, Some(body), &auth.csrf()).await {
                            Ok(_) => onsaved.call(()),
                            Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                },
                div { class: "modal-form-body",
                    fieldset { class: "bare-fieldset", disabled: busy(),
                        Notice { message: error() }
                        if editing { p { class: "small muted", "Name and access policy apply now. Changing address families, subnets or gateways requires detaching all VMs." } }
                        Input { label: "Network name", id: "network-name", value: draft().name, required: true,
                            onchange: move |value| draft.write().name = value,
                        }
                        AliasHint { kind: "network name", value: draft().name, previous }
                        fieldset { legend { "Address families" }
                            div { class: "radio-group", role: "radiogroup", "aria-label": "Address families",
                                for (family, label, id) in [
                                    (Families::Ipv4, "IPv4", "ipv4"),
                                    (Families::Ipv6, "IPv6", "ipv6"),
                                    (Families::Dual, "Dual stack", "dual"),
                                ] {
                                    label {
                                        input { r#type: "radio", name: "network-families", id: "network-families-{id}",
                                            checked: draft().families == family,
                                            onchange: move |_| draft.write().families = family,
                                        }
                                        "{label}"
                                    }
                                }
                            }
                        }
                        if draft().families.is_ipv4() { AddressFields { draft, ipv6: false } }
                        if draft().families.is_ipv6() { AddressFields { draft, ipv6: true } }
                        fieldset { legend { "Access policy"
                            Info { title: "Network access policies",
                                "Firemage only allows the VM's configured proxy and tunnel ports. Specific host IP allows all ports at the selected host addresses. Explicit service and hardware grants can add their own limited paths to a managed network."
                            }
                        }
                            div { class: "radio-stack",
                                for (value, label, description) in [
                                    ("isolated", "Isolated", "No network access except explicit service or hardware grants."),
                                    ("firemage-only", "Firemage only", "Per-VM HTTP rules and TCP tunnels. Direct access is blocked."),
                                    ("host-only", "Specific host IP", "One explicit host address per selected family."),
                                    ("unrestricted", "Unrestricted", "Routed host and external network access."),
                                ] {
                                    label {
                                        input { r#type: "radio", name: "network-policy", checked: draft().policy == value,
                                            onchange: move |_| draft.write().policy = value.into(),
                                        }
                                        span { strong { "{label}" } small { "{description}" } }
                                    }
                                }
                            }
                        }
                        if draft().policy == "host-only" {
                            if draft().families.is_ipv4() {
                                Input { label: "Allowed host IPv4 address", id: "network-allowed", value: draft().address,
                                    required: draft().families == Families::Ipv4,
                                    onchange: move |value| draft.write().address = value,
                                }
                            }
                            if draft().families.is_ipv6() {
                                Input { label: "Allowed host IPv6 address", id: "network-allowed6", value: draft().address6,
                                    required: draft().families == Families::Ipv6,
                                    onchange: move |value| draft.write().address6 = value,
                                }
                            }
                            if draft().families == Families::Dual {
                                p { class: "small muted", "Enter at least one host address. A family with no host address stays blocked." }
                            }
                        }
                    }
                }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { class: "primary", r#type: "submit", disabled: busy(), "Save network" }
                }
            }
        }
    }
}
