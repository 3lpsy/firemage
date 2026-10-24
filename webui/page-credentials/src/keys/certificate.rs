use crate::{CredentialPicker, upload::MaterialFile};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Modal, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{ManagedIdentity, UnlockMode};
use serde_json::json;

#[component]
pub fn CertificateEditor(
    row: ManagedIdentity,
    onclose: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    let row = use_hook(|| row.clone());
    let auth = use_auth();
    let mut certificate = use_signal(String::new);
    let mut asset = use_signal(String::new);
    let mut passphrase = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! { Modal { title: "Import certificate", onclose: move |_| { passphrase.set(String::new()); onclose.call(()); },
        form { onsubmit: move |event| {
            event.prevent_default(); if busy() { return; }
            let body = json!({"generation":row.generation, "certificate_base64": (!certificate().is_empty()).then_some(certificate()),
                "certificate_asset_id":(!asset().is_empty()).then_some(asset()), "passphrase":(!passphrase().is_empty()).then_some(passphrase())});
            let validated = serde_json::from_value::<firemage_wire::IdentityCertificateUpdate>(body.clone()).map_err(|e|e.to_string()).and_then(|v|v.validate().map_err(|e|e.to_string()));
            if let Err(message) = validated { error.set(message); return; }
            let path = format!("/v1/identities/{}/certificate",encode(&row.id));
            busy.set(true); error.set(String::new()); passphrase.set(String::new());
            spawn(async move {
                match request("POST",&path,Some(body),&auth.csrf()).await {
                    Ok(_) => onchanged.call(()), Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            Notice { message: error() }
            p { "The certificate must match the existing key. Firemage keeps that key and publishes a new credential revision." }
            MaterialFile { label: "Public certificate file", disabled: busy(), onchange: move |value| { certificate.set(value); asset.set(String::new()); } }
            CredentialPicker { id: "renew-certificate", label: "Or certificate asset", endpoint: "/v1/assets/page", value: asset(), disabled: busy(),
                onchange: move |value| { asset.set(value); certificate.set(String::new()); } }
            if row.active.unlock_mode == UnlockMode::Manual {
                Field { label: "Key passphrase", id: "renew-passphrase", kind: "password", value: passphrase, required: true, disabled: busy() }
            }
            div { class: "actions end", button { r#type: "submit", class: "primary", disabled: busy(), "Import certificate" } }
        }
    } }
}
