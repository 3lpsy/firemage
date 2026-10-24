use crate::{api, grant_form::GrantForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{get, text};
use firemage_webui_provider_auth::use_auth;
use uuid::Uuid;

#[component]
pub fn GrantEditor(
    #[props(default)] vm_id: Option<Uuid>,
    #[props(default)] grant_id: Option<Uuid>,
    #[props(default)] device_id: Option<Uuid>,
) -> Element {
    let auth = use_auth();
    let mut selected_vm = use_signal(|| vm_id.map(|id| id.to_string()).unwrap_or_default());
    let inventory = use_resource(api::inventory);
    let vms = use_resource(|| async { get("/v1/vms").await });
    let status = use_resource(move || {
        let id = selected_vm().parse::<Uuid>().ok();
        async move {
            match id {
                Some(id) => api::vm(id).await.map(Some),
                None => Ok(None),
            }
        }
    });
    let back = vm_id.map_or_else(|| "#hardware".into(), |id| format!("#vms/{id}/hardware"));
    rsx! {
        div { class: "hardware-editor",
            div { class: "heading", h1 { if grant_id.is_some() { "Edit hardware access" } else { "Grant hardware access" } } }
            if !auth.is_admin() && grant_id.is_none() {
                Notice { message: "An administrator must grant new hardware access." }
                a { class: "button", href: back, "Back" }
            } else {
                div { class: "field", label { r#for: "hardware-vm", "Virtual machine" }
                    firemage_webui_component_controls::ResourceSelect { id: "hardware-vm", value: selected_vm(), disabled: grant_id.is_some(), placeholder: "Choose a VM",
                        options: vms.read().as_ref().and_then(|r|r.as_ref().ok()).and_then(serde_json::Value::as_array).into_iter().flatten().map(|vm|(text(vm,"id"),text(&vm["spec"],"name"))).collect(),
                        onchange: move |id| selected_vm.set(id),
                    }
                }
                if let Some(Err(message)) = vms.read().as_ref() { Notice { message: message.clone() } }
                if let Some(Err(message)) = inventory.read().as_ref() { Notice { message: message.clone() } }
                match status.read().as_ref() {
                    Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                    Some(Ok(Some(status))) => {
                        let vm = vms.read().as_ref().and_then(|value| value.as_ref().ok()).and_then(|value| value.as_array())
                            .and_then(|rows| rows.iter().find(|vm| text(vm, "id") == selected_vm())).cloned();
                        if let (Some(vm), Some(Ok(inventory))) = (vm, inventory.read().as_ref()) {
                            rsx! { GrantForm { key: "{status.vm_id}", vm, initial: status.clone(), devices: inventory.devices.clone(), grant_id, device_id, back } }
                        } else { rsx! { p { class: "muted", "Loading hardware…" } } }
                    },
                    _ => rsx! { p { class: "muted", "Choose a VM to configure its device access." } a { class: "button", href: back, "Cancel" } },
                }
            }
        }
    }
}
