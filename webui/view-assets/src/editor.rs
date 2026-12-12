use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{FileAsset, ensure_alias_change};
use serde_json::json;

#[component]
pub fn AliasEditor(
    asset: FileAsset,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let stored = asset.alias.clone();
    let alias = use_signal(|| stored.clone());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! {
        Modal { title: "Edit asset alias", onclose: move |_| { if !busy() { onclose.call(()); } },
            form { onsubmit: move |event| {
                event.prevent_default(); if busy() { return; }
                let value = alias();
                if let Err(message) = ensure_alias_change("asset alias", &value, Some(&asset.alias)) { error.set(message.to_string()); return; }
                let path = format!("/v1/assets/{}", encode(&asset.id));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request("PUT", &path, Some(json!({"alias":value})), &auth.csrf()).await {
                        Ok(_) => onsaved.call(()), Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                AliasField { id: "asset-edit-alias", value: alias, disabled: busy(), previous: stored }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy(), if busy() { "Saving…" } else { "Save alias" } }
                }
            }
        }
    }
}

#[component]
pub fn AliasField(
    id: String,
    mut value: Signal<String>,
    disabled: bool,
    #[props(default)] previous: Option<String>,
) -> Element {
    rsx! {
        div { class: "field",
            div { class: "secret-field-label", label { r#for: id.clone(), "Alias" }
                Info { title: "Asset alias", "Unique name in your asset library, used in VM configurations. Renaming preserves existing attachments." }
            }
            input { id, value: value(), required: true, maxlength: 63, disabled, placeholder: "app-config", oninput: move |event| value.set(event.value()) }
            AliasHint { kind: "asset alias", value: value(), previous, hint: "Letters, digits and dashes. Unique in your asset library." }
        }
    }
}
