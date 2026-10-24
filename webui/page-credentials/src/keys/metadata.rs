use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Modal, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::ManagedIdentity;
use serde_json::json;

#[component]
pub fn MetadataEditor(
    row: ManagedIdentity,
    onclose: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    let row = use_hook(|| row.clone());
    let auth = use_auth();
    let alias = use_signal(|| row.alias.clone());
    let description = use_signal(|| row.description.clone());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! { Modal { title: "Edit credential", onclose: move |_| { if !busy() { onclose.call(()); } },
        form { onsubmit: move |event| {
            event.prevent_default();
            if busy() { return; }
            let input = firemage_wire::IdentityUpdate { generation: row.generation, alias: alias(), description: description(), enabled: row.enabled };
            if let Err(message) = firemage_wire::ensure_identity_alias(&input.alias).and_then(|()|firemage_wire::ensure_identity_text(&input.description, 2048, "description")) { error.set(message.to_string()); return; }
            let path = format!("/v1/identities/{}", encode(&row.id));
            busy.set(true); error.set(String::new());
            spawn(async move {
                match request("PATCH", &path, Some(json!(input)), &auth.csrf()).await {
                    Ok(_) => onchanged.call(()), Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            Notice { message: error() }
            Field { label: "Name", id: "credential-edit-alias", value: alias, required: true, disabled: busy() }
            Field { label: "Description", id: "credential-edit-description", value: description, disabled: busy() }
            div { class: "actions end",
                button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                button { r#type: "submit", class: "primary", disabled: busy(), "Save" }
            }
        }
    } }
}
