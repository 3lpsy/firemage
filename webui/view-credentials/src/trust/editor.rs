use crate::upload::MaterialFile;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Modal, Notice, ResourceConnectionField};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::ServerTrust;
use serde_json::json;

#[component]
pub fn TrustEditor(
    #[props(default)] row: Option<ServerTrust>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<String>,
) -> Element {
    let row = use_hook(|| row.clone());
    let auth = use_auth();
    let alias = use_signal(|| row.as_ref().map(|r| r.alias.clone()).unwrap_or_default());
    let description = use_signal(|| {
        row.as_ref()
            .map(|r| r.description.clone())
            .unwrap_or_default()
    });
    let config = row
        .as_ref()
        .map(|r| serde_json::to_value(&r.configuration).unwrap_or_default())
        .unwrap_or(json!({"kind":"ssh","host":"","port":22,"mode":"preapproved"}));
    let mut kind = use_signal(|| config["kind"].as_str().unwrap_or("ssh").to_owned());
    let host = use_signal(|| config["host"].as_str().unwrap_or_default().to_owned());
    let port = use_signal(|| config["port"].as_u64().unwrap_or(22).to_string());
    let mut mode = use_signal(|| config["mode"].as_str().unwrap_or("preapproved").to_owned());
    let mut roots = use_signal(|| {
        config["roots_mode"]
            .as_str()
            .unwrap_or("system_and_provided")
            .to_owned()
    });
    let mut connection = use_signal(|| {
        if row.is_some() {
            serde_json::from_value(config["connection"].clone()).ok()
        } else {
            Some(firemage_wire::OutboundConnection::direct())
        }
    });
    let legacy_proxy = config["upstream_proxy_id"].clone();
    let owner = row
        .as_ref()
        .map(|row| row.owner_id.clone())
        .unwrap_or_else(|| firemage_webui_provider_api::text(&auth.session.read()["user"], "id"));
    let mut material = use_signal(String::new);
    let mut confirmed = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let replacing = row.is_some();
    rsx! { Modal { title: if replacing { "Edit server trust" } else { "Add server trust" }, onclose,
        form { onsubmit: move |event| {
            event.prevent_default(); if busy() { return; }
            if replacing && !confirmed() { error.set("Review the trusted fingerprints and confirm this change.".into()); return; }
            let configuration = if kind() == "ssh" { json!({"kind":"ssh", "host":host(), "port":port().parse::<u16>().unwrap_or(0), "mode":mode(), "connection":connection(), "upstream_proxy_id": if connection().is_none(){legacy_proxy.clone()}else{serde_json::Value::Null}}) }
                else { json!({"kind":"tls", "roots_mode":roots()}) };
            let body = json!({"alias": alias(), "description":description(), "configuration": configuration, "public_material_base64": (!material().is_empty()).then_some(material())});
            let validation = serde_json::from_value::<firemage_wire::TrustInput>(body.clone()).map_err(|e|e.to_string()).and_then(|v|v.validate().map_err(|e|e.to_string()));
            if let Err(message) = validation { error.set(message); return; }
            let (method, path, body) = if let Some(row) = &row {
                ("PUT", format!("/v1/server-trust/{}", encode(&row.id)), json!({"generation":row.generation,"expected_fingerprints":row.fingerprints,"input":body}))
            } else { ("POST", "/v1/server-trust".into(), body) };
            busy.set(true); error.set(String::new());
            spawn(async move {
                match request(method, &path, Some(body), &auth.csrf()).await {
                    Ok(value) => onsaved.call(value["id"].as_str().unwrap_or_default().to_owned()), Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            Notice { message: error() }
            Field { label: "Alias", id: "trust-alias", value: alias, required: true, disabled: busy() }
            Field { label: "Description", id: "trust-description", value: description, disabled: busy() }
            label { class: "field", span { "Protocol" } select { value: kind(), disabled: busy() || replacing, onchange: move |e| kind.set(e.value()),
                option { value: "ssh", selected: kind() == "ssh", "SSH" } option { value: "tls", selected: kind() == "tls", "HTTPS" }
            } }
            if kind() == "ssh" {
                Field { label: "Exact hostname", id: "trust-host", value: host, required: true, disabled: busy() }
                Field { label: "Port", id: "trust-port", value: port, kind: "number", required: true, disabled: busy() }
                label { class: "field", span { "Host verification" } select { value: mode(), disabled: busy(), onchange: move |e| mode.set(e.value()),
                    option { value: "preapproved", selected: mode() == "preapproved", "Import verified host key or host CA" }
                    option { value: "tofu", selected: mode() == "tofu", "Trust on first use" }
                } }
                if mode() == "tofu" { p { "Firemage connects to this endpoint and pins its first host key before enabling access. Verify the network before first enrollment. A changed key blocks access until you replace trust explicitly." } }
                ResourceConnectionField { id: "trust-connection", owner, value: connection(), disabled: busy(), onchange: move |value|connection.set(Some(value)) }
            } else {
                label { class: "field", span { "Server certificate roots" } select { value: roots(), disabled: busy(), onchange: move |e| roots.set(e.value()),
                    option { value: "system_and_provided", selected: roots() == "system_and_provided", "System and provided roots" } option { value: "provided_only", selected: roots() == "provided_only", "Provided roots only" }
                } }
            }
            MaterialFile { label: if kind() == "ssh" { "Verified known_hosts, server key or host CA" } else { "Public CA certificates" }, disabled: busy(), onchange: move |value| material.set(value) }
            if let Some(row) = &row {
                p { class: "mono small", r#"Currently trusted: {row.fingerprints.join(", ")}"# }
                if let Some(observed) = &row.observed_fingerprint { p { class: "mono small", "Observed: {observed}" } }
                label { class: "check", input { r#type: "checkbox", required: true, checked: confirmed(), disabled: busy(), onchange: move |e| confirmed.set(e.checked()) }
                    "I verified the replacement trust through a trusted channel."
                }
            }
            div { class: "actions end", button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                button { r#type: "submit", class: "primary", disabled: busy(), "Save server trust" } }
        }
    } }
}
