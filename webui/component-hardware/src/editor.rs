use crate::{api, grant_form::GrantForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_layout::{Crumb, FormActions, FormHeading, FormPage};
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
    let error = use_signal(String::new);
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
    let back = vm_id.map_or_else(|| "/hardware".into(), |id| format!("/vms/{id}/hardware"));
    let heading = FormHeading {
        crumbs: vec![Crumb::link(
            if vm_id.is_some() {
                "VM hardware"
            } else {
                "Hardware"
            },
            back.clone(),
        )],
        current: if grant_id.is_some() { "Edit" } else { "Grant" }.into(),
        title: if grant_id.is_some() {
            "Edit hardware access"
        } else {
            "Grant hardware access"
        }
        .into(),
    };
    if !auth.is_admin() && grant_id.is_none() {
        return rsx! {
            div { class: "hardware-editor",
                div { class: "heading", h1 { "{heading.title}" } }
                Notice { message: "An administrator must grant new hardware access." }
                Link { class: "button", to: back, "Back" }
            }
        };
    }
    let picker = rsx! {
        div { class: "field", label { r#for: "hardware-vm", "Virtual machine" }
            firemage_webui_component_controls::ResourceSelect { id: "hardware-vm", value: selected_vm(), disabled: grant_id.is_some(), placeholder: "Choose a VM",
                options: vms.read().as_ref().and_then(|r|r.as_ref().ok()).and_then(serde_json::Value::as_array).into_iter().flatten().map(|vm|(text(vm,"id"),text(&vm["spec"],"name"))).collect(),
                onchange: move |id| selected_vm.set(id),
            }
        }
        if let Some(Err(message)) = vms.read().as_ref() { Notice { message: message.clone() } }
        if let Some(Err(message)) = inventory.read().as_ref() { Notice { message: message.clone() } }
    };
    let status = status.read();
    let vm = vms
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .and_then(|value| value.as_array())
        .and_then(|rows| rows.iter().find(|vm| text(vm, "id") == selected_vm()))
        .cloned();
    if let (Some(Ok(Some(status))), Some(vm), Some(Ok(inventory))) =
        (status.as_ref(), vm, inventory.read().as_ref())
    {
        return rsx! { GrantForm { key: "{status.vm_id}", vm, initial: status.clone(), devices: inventory.devices.clone(), grant_id, device_id, back, heading, picker } };
    }
    // Until a VM and its access load, the page shows the picker with Save blocked.
    rsx! {
        FormPage { class: "hardware-editor", heading, error,
            actions: FormActions { submit: "Save access".into(), blocked: true, ..FormActions::default() },
            oncancel: move |_| firemage_webui_routes::leave(&back), onsubmit: move |_| {},
            {picker}
            if let Some(Err(message)) = status.as_ref() { Notice { message: message.clone() } }
            else if matches!(status.as_ref(), Some(Ok(Some(_)))) { p { class: "muted", "Loading hardware…" } }
            else { p { class: "muted", "Choose a VM to configure its device access." } }
        }
    }
}
