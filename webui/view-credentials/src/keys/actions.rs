use crate::CredentialPicker;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{ManagedIdentity, UnlockMode};
use serde_json::json;

#[component]
pub fn KeyActions(row: ManagedIdentity, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut dialog = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut act = move |(method, path, body): (&'static str, String, serde_json::Value)| {
        if busy() {
            return;
        }
        busy.set(true);
        error.set(String::new());
        spawn(async move {
            match request(method, &path, Some(body), &auth.csrf()).await {
                Ok(_) => onchanged.call(()),
                Err(message) => error.set(message),
            }
            busy.set(false);
        });
    };
    let update = row.clone();
    let lock_id = row.id.clone();
    let delete_id = row.id.clone();
    rsx! {
        Notice { message: error() }
        div { class: "actions",
            button { disabled: busy(), onclick: move |_| dialog.set("grant".into()), "Grant access" }
            if auth.is_admin() {
            button { disabled: busy(), onclick: move |_| dialog.set("edit".into()), "Edit" }
            button { disabled: busy(), onclick: move |_| dialog.set("rotate".into()), "Rotate" }
            if row.purpose != firemage_wire::IdentityPurpose::GitSigning {
                button { disabled: busy(), onclick: move |_| dialog.set("certificate".into()), "Import certificate" }
            }
            button { disabled: busy(), onclick: move |_| act(("PATCH", format!("/v1/identities/{}", encode(&update.id)), json!({"generation": update.generation, "alias": update.alias, "description": update.description, "enabled": !update.enabled}))),
                if row.enabled { "Disable" } else { "Enable" } }
            }
            if row.active.unlock_mode == UnlockMode::Manual {
                button { disabled: busy(), onclick: move |_| dialog.set("unlock".into()), "Unlock for a VM" }
                if auth.is_admin() { button { disabled: busy(), onclick: move |_| act(("POST", format!("/v1/identities/{}/lock", encode(&lock_id)), json!({"vm_ids":[]}))), "Lock all VMs" } }
            }
            if auth.is_admin() { button { class: "danger subtle", disabled: busy() || row.vm_count > 0, onclick: move |_| dialog.set("delete".into()), "Delete" } }
            Link { class: "button subtle", to: format!("/credentials/activity/{}", row.id), "Activity" }
        }
        match dialog().as_str() {
            "edit" if auth.is_admin() => rsx! { super::metadata::MetadataEditor { row: row.clone(), onclose: move |_| dialog.set(String::new()), onchanged: move |_| { dialog.set(String::new()); onchanged.call(()); } } },
            "certificate" if auth.is_admin() => rsx! { super::certificate::CertificateEditor { row: row.clone(), onclose: move |_| dialog.set(String::new()), onchanged: move |_| { dialog.set(String::new()); onchanged.call(()); } } },
            "rotate" if auth.is_admin() => rsx! { super::editor::KeyEditor { row: row.clone(), onclose: move |_| dialog.set(String::new()), onsaved: move |_| { dialog.set(String::new()); onchanged.call(()); } } },
            "grant" => rsx! { crate::bindings::Grant { identity: row.clone(), onclose: move |_| dialog.set(String::new()), onchanged: move |_| { dialog.set(String::new()); onchanged.call(()); } } },
            "unlock" => rsx! { Unlock { id: row.id.clone(), onclose: move |_| dialog.set(String::new()), onchanged: move |_| { dialog.set(String::new()); onchanged.call(()); } } },
            "delete" if auth.is_admin() => rsx! { Confirm { title: "Delete credential?", description: "Remove this credential and its protected private material. Credentials with VM grants must be detached first.", label: "Delete credential",
                onclose: move |_| dialog.set(String::new()), onconfirm: move |_| { dialog.set(String::new()); act(("DELETE", format!("/v1/identities/{}", encode(&delete_id)), serde_json::Value::Null)); } } },
            _ => rsx! {},
        }
    }
}

#[component]
fn Unlock(id: String, onclose: EventHandler<()>, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut vm = use_signal(String::new);
    let mut passphrase = use_signal(String::new);
    let duration = use_signal(|| "3600".to_owned());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! { Modal { title: "Unlock for a VM", onclose: move |_| { passphrase.set(String::new()); onclose.call(()); },
        form { onsubmit: move |event| {
            event.prevent_default(); if busy() { return; }
            let lifetime = if duration().trim().is_empty() { None } else {
                let Ok(seconds) = duration().parse::<u64>() else { error.set("Enter 60 to 86400 seconds, or leave empty until the worker exits.".into()); return; };
                if !(60..=86400).contains(&seconds) { error.set("Enter 60 to 86400 seconds, or leave empty until the worker exits.".into()); return; }
                Some(seconds)
            };
            let body = json!({"vm_ids": [vm()], "passphrase": passphrase(), "lifetime_seconds": lifetime});
            let path = format!("/v1/identities/{}/unlock", encode(&id));
            busy.set(true); error.set(String::new()); passphrase.set(String::new());
            spawn(async move {
                match request("POST", &path, Some(body), &auth.csrf()).await {
                    Ok(_) => onchanged.call(()), Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            Notice { message: error() }
            CredentialPicker { id: "unlock-vm", label: "VM", endpoint: "/v1/vms/page", value: vm(), required: true, disabled: busy(), onchange: move |value| vm.set(value) }
            Field { label: "Passphrase", id: "unlock-passphrase", kind: "password", value: passphrase, required: true, disabled: busy() }
            Field { label: "Unlock lifetime (seconds, optional)", id: "unlock-lifetime", kind: "number", value: duration, disabled: busy() }
            p { "Leave lifetime empty to unlock until the credential worker exits. This applies only to the selected VM. Restarting its worker locks the key again." }
            div { class: "actions end", button { r#type: "submit", class: "primary", disabled: busy(), "Unlock" } }
        }
    } }
}
