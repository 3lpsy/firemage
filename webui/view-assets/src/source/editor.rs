use super::{SourceFields, SourceForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Info, Modal, Notice};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::FileAsset;
use serde_json::Value;

#[component]
pub fn SourceEditor(
    asset: FileAsset,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let path = format!("/v1/assets/{}/source", encode(&asset.id));
    let busy = use_signal(|| false);
    let mut source = use_resource(move || {
        let path = path.clone();
        async move { get(&path).await }
    });
    rsx! { Modal { title: "Configure asset source", onclose: move |_| { if !busy() { onclose.call(()); } },
        match source.read().as_ref() {
            Some(Ok(view)) if !view.is_null() => rsx! { SourceEditorLoaded { asset, view: view.clone(), busy, onclose, onsaved } },
            Some(Ok(_)) => rsx! { Notice { message: "This asset has no retained remote source." } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } button { onclick: move |_| source.restart(), "Retry source" } },
            None => rsx! { p { role: "status", "Loading source…" } },
        }
    } }
}

#[component]
fn SourceEditorLoaded(
    asset: FileAsset,
    view: Value,
    mut busy: Signal<bool>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let parsed = SourceForm::from_view(&view);
    let mut form = use_signal(|| parsed.clone().unwrap_or_default());
    let mut error = use_signal(|| parsed.err().unwrap_or_default());
    let usage = crate::credential_usage::use_credential_usage(asset.id.clone());
    let revision = view["revision"].as_u64();
    let owner = text(&auth.session.read()["user"], "id");
    let path = format!("/v1/assets/{}/source", encode(&asset.id));
    rsx! { form { class: "modal-form", onsubmit: move |event| {
        event.prevent_default();
        if busy() || !crate::credential_usage::is_unreferenced(usage) { return; }
        let Some(revision) = revision else { error.set("Source revision is unavailable. Reopen this dialog.".into()); return; };
        let body = match form.read().update_body(revision) { Ok(body) => body, Err(message) => { error.set(message); return; } };
        let path = path.clone(); busy.set(true); error.set(String::new());
        spawn(async move {
            match request("PUT", &path, Some(body), &auth.csrf()).await {
                Ok(_) => onsaved.call(()), Err(message) => error.set(message),
            }
            busy.set(false);
        });
    },
        div { class: "modal-form-body",
            Notice { message: error() }
            crate::credential_usage::CredentialUsage { usage }
            p { "{asset.alias}" }
            SourceFields { form, owner, disabled: busy(), editing: true }
            if let Some(key) = view.get("observed_host_key").filter(|value| !value.is_null()) {
                p { class: "small mono", "Stored SSH host key: {text(key, \"host\")}:{key[\"port\"]} · {text(key, \"fingerprint\")}" }
                if form.read().auth.ssh && form.read().auth.host_key_mode == "tofu" {
                label { class: "check", input { id: "asset-reset-host-key", r#type: "checkbox", checked: form.read().reset_host_key, disabled: busy(), onchange: move |e| form.write().reset_host_key = e.checked() }
                    "Reset stored host trust"
                    Info { title: "Reset stored host trust", "The next successful SSH connection records the server's current key. Only reset after independently verifying that the host key change is expected." }
                }
                }
            }
            p { class: "small muted", "Saving fetches and verifies the source before replacing the cached version. A failed fetch keeps the previous source and contents." }
        }
        div { class: "actions end",
            button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
            button { r#type: "submit", class: "primary", disabled: busy() || revision.is_none() || !crate::credential_usage::is_unreferenced(usage), if busy() { "Fetching…" } else { "Save source" } }
        }
    } }
}
