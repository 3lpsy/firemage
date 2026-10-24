use super::{fields::KeyFields, model::KeyDraft};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Modal, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::ManagedIdentity;
use serde_json::{Value, json};

#[component]
pub fn KeyEditor(
    #[props(default)] row: Option<ManagedIdentity>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<String>,
) -> Element {
    let row = use_hook(|| row.clone());
    let auth = use_auth();
    let rotating = row.is_some();
    let mut draft = use_signal(|| KeyDraft::new(row.as_ref()));
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut preview = use_signal(|| None::<Value>);
    use_effect(move || {
        let _ = draft.read();
        preview.set(None);
    });
    rsx! {
        Modal { title: if rotating { "Rotate credential" } else { "Add credential" }, onclose: move |_| { if !busy() { draft.set(KeyDraft::default()); onclose.call(()); } },
            form { onsubmit: move |event| {
                event.prevent_default(); if busy() { return; }
                let body = match draft.read().payload() { Ok(body) => body, Err(message) => { error.set(message); return; } };
                let path = row.as_ref().map(|r| format!("/v1/identities/{}/rotate", encode(&r.id))).unwrap_or_else(|| "/v1/identities/import".into());
                let body = row.as_ref().map(|r| json!({"generation": r.generation, "material": body.clone()})).unwrap_or(body);
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request("POST", &path, Some(body), &auth.csrf()).await {
                        Ok(value) => { draft.set(KeyDraft::default()); preview.set(None); onsaved.call(value["id"].as_str().unwrap_or_default().to_owned()); }
                        Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                KeyFields { draft, rotating, busy: busy() }
                if draft.read().source != "generate" {
                    button { r#type: "button", disabled: busy(), onclick: move |_| {
                        let body = match draft.read().payload() { Ok(body) => body, Err(message) => { error.set(message); return; } };
                        busy.set(true); error.set(String::new());
                        spawn(async move {
                            match request("POST", "/v1/identities/validate", Some(body), &auth.csrf()).await {
                                Ok(value) => preview.set(Some(value)), Err(message) => error.set(message),
                            }
                            busy.set(false);
                        });
                    }, "Inspect key and certificate" }
                }
                if let Some(value) = preview() {
                    dl { class: "key-values",
                        dt { "Algorithm" } dd { r#"{value["algorithm"].as_str().unwrap_or_default()}"# }
                        dt { "Fingerprint" } dd { class: "mono small", r#"{value["fingerprint"].as_str().unwrap_or_default()}"# }
                    }
                    if let Some(references) = value["remaining_generic_references"].as_array().filter(|items|!items.is_empty()) {
                        h3 { "Original secret remains in use" }
                        p { "These uses still have access to the original secret. Importing a credential does not revoke them." }
                        ul { for reference in references { li { {reference.as_str().unwrap_or_default()} } } }
                    }
                    for warning in value["warnings"].as_array().into_iter().flatten() { p { "{warning.as_str().unwrap_or_default()}" } }
                }
                if rotating { p { "Existing VM grants stay in place. Active connections are fenced when the revision changes." } }
                else { p { "No VM access is granted until you add a binding." } }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| { draft.set(KeyDraft::default()); onclose.call(()); }, "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy(), if busy() { "Saving…" } else if rotating { "Rotate credential" } else { "Create credential" } }
                }
            }
        }
    }
}
