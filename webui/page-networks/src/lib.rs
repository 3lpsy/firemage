//! Named network policy inventory and editor.
mod editor;
mod fields;
mod gateway;
mod model;
#[cfg(test)]
mod tests;
mod traffic;
use dioxus::prelude::*;
use editor::NetworkEditor;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;
#[component]
pub fn Networks() -> Element {
    let auth = use_auth();
    let mut refresh = use_signal(|| 0);
    let pagination = use_pagination(String::new());
    let mut editor = use_signal(|| None::<Value>);
    let mut deleting = use_signal(|| None::<Value>);
    let mut error = use_signal(String::new);
    let mut expanded = use_signal(|| None::<String>);
    let rows = use_resource(move || {
        let _ = refresh();
        async { get("/v1/networks").await }
    });
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "heading",
            div {
                div { class: "eyebrow", "CONNECTIVITY" }
                h1 { "Networks" }
            }
            if auth.is_admin() {
                button {
                    class: "primary",
                    onclick: move | _ | editor
                                                .set(Some(Value::Null)),
                    "+ Create network"
                }
            }
        }
        Notice { message: error() }
        div { class: "policy-guide",
            span { class: "purple",
                Icon { name: "networks" }
            }
            p {
                "VMs have no interface until you attach a network."
            }
            Info { title: "Network policies",
                "Firemage only routes guest requests through the VM's HTTP proxy rules and TCP tunnels. Isolated allows only explicit service or hardware grants. Specific host IP permits selected host addresses. Unrestricted enables routed access. A VM with no network attachment has no network device."
            }
        }
        match rows.read().as_ref() {
            Some(Ok(value)) => rsx! {
                if value.as_array().is_none_or(Vec::is_empty) {
                    Empty {
                        title: "No networks defined",
                        description: "Create a network when a VM needs an interface or controlled host access.",
                    }
                } else {
                    table {
                        thead {
                            tr {
                                th { "NAME" }
                                th { "SUBNETS" }
                                th { "GATEWAYS" }
                                th { "POLICY" }
                                th { "" }
                                th { "aria-label": "Traffic" }
                            }
                        }
                        tbody {
                            for row in pagination.slice(value.as_array().map_or(&[][..], Vec::as_slice)) {
                                {
                                let id = text(row, "id");
                                let name = text(row, "name");
                                let open = expanded().as_deref() == Some(id.as_str());
                                let toggle_id = id.clone();
                                rsx! {
                                tr { key: "{id}", class: if open { "vm-row selected" } else { "vm-row" },
                                    td {
                                        strong { "{name}" }
                                    }
                                    td { class: "mono network-address",
                                        for field in ["subnet", "subnet6"] {
                                            if let Some(address) = row[field].as_str() { div { "{address}" } }
                                        }
                                    }
                                    td { class: "mono network-address",
                                        for field in ["gateway", "gateway6"] {
                                            if let Some(address) = row[field].as_str() { div { "{address}" } }
                                        }
                                    }
                                    td {
                                        Status { value: text(&row["policy"], "mode") }
                                        for field in ["address", "address6"] {
                                            if let Some(address) = row["policy"][field].as_str() {
                                                small { class: "mono network-address", "{address}" }
                                            }
                                        }
                                    }
                                    td {
                                        if auth.is_admin() {
                                            div { class: "actions end",
                                                button {
                                                    onclick: {
                                                        let row = row.clone();
                                                        move |_| editor.set(Some(row.clone()))
                                                    },
                                                    "Edit"
                                                }
                                                button {
                                                    class: "danger subtle",
                                                    onclick: {
                                                        let row = row.clone();
                                                        move |_| deleting.set(Some(row.clone()))
                                                    },
                                                    "Delete"
                                                }
                                            }
                                        }
                                    }
                                    td { class: "vm-row-chevron",
                                        RowDisclosure { class: "network-traffic-toggle", open,
                                            label: "Toggle {name} details",
                                            onclick: move |_| expanded.set(if open { None } else { Some(toggle_id.clone()) }),
                                        }
                                    }
                                }
                                if open {
                                    tr { key: "{id}-traffic", class: "network-traffic-row",
                                        td { colspan: "6", traffic::Traffic { id: id.clone(), name: name.clone() } }
                                    }
                                }
                                }
                                }
                            }
                        }
                    }
                }
                Pager { pagination, total: value.as_array().map_or(0, Vec::len) }
            },
            Some(Err(e)) => rsx! {
                Notice { message: e.clone() }
            },
            None => rsx! {
                p { class: "muted", "Loading networks…" }
            },
        }
        if let Some(initial) = editor() {
            NetworkEditor {
                initial,
                onclose: move |_| editor.set(None),
                onsaved: move |_| {
                    editor.set(None);
                    refresh += 1;
                },
            }
        }
        if let Some(row) = deleting() {
            Confirm {
                title: "Delete network?",
                description: format!("Remove {}? Detach it from all VMs first.", text(&row, "name")),
                label: "Delete network",
                onclose: move |_| deleting.set(None),
                onconfirm: move |_| {
                    let name = text(&row, "id");
                    deleting.set(None);
                    spawn(async move {
                        match request(
                                "DELETE",
                                &format!("/v1/networks/{}", encode(&name)),
                                None,
                                &auth.csrf(),
                            )
                            .await
                        {
                            Ok(_) => refresh += 1,
                            Err(e) => error.set(e),
                        }
                    });
                },
            }
        }
    }
}
