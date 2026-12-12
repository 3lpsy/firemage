use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_hardware::{Events, api, labels};
use firemage_webui_provider_api::request;
use firemage_webui_provider_auth::use_auth;
use uuid::Uuid;

#[component]
pub(crate) fn DevicePage(id: Uuid) -> Element {
    let mut refresh = use_signal(|| 0);
    let inventory = use_resource(move || {
        let _ = refresh();
        api::inventory()
    });
    let state = inventory.read();
    let device = state
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .and_then(|value| value.devices.iter().find(|row| row.id == id));
    let back = device.map_or_else(
        || "/hardware".to_owned(),
        |row| format!("/hardware/{}", labels::method_slug(row.identity.method())),
    );
    rsx! {
        Link { to: back, "Hardware" }
        match (state.as_ref(), device) {
            (None, _) => rsx! { p { class: "muted", "Loading device…" } },
            (Some(Err(message)), _) => rsx! { Notice { message: message.clone() } },
            (Some(Ok(_)), None) => rsx! { Notice { message: "Device unavailable or access withdrawn." } },
            (Some(Ok(_)), Some(device)) => rsx! { DeviceDetails { key: "{device.id}-{device.revision}", device: device.clone(), onchanged: move |_| refresh += 1 } },
        }
    }
}

#[component]
fn DeviceDetails(device: HardwareDevice, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let alias = use_signal(|| device.alias.clone());
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let tab = labels::method_slug(device.identity.method());
    rsx! {
        div { class: "heading", h1 { "{device.alias}" }
            div { class: "actions",
                button { class: "icon-button", "aria-label": "Refresh device", onclick: move |_| onchanged.call(()), Icon { name: "refresh" } }
                if auth.is_admin() { Link { class: "button primary", to: format!("/hardware/grants/new/device/{}", device.id), "Grant access" } }
            }
        }
        Notice { message: error() }
        if let Some(message) = &device.error { Notice { message: message.clone() } }
        dl { class: "key-values",
            dt { "Method" } dd { "{labels::method(device.identity.method())}" }
            dt { "Identifier" } dd { class: "mono hardware-identity", "{labels::identity(&device.identity)}" }
            dt { "State" } dd { "{labels::state(device.state)}" }
            dt { "Lifetime" } dd { "{labels::lifetime(device.lifetime)}" }
            dt { "Connections" } dd { "{device.active_connections}" }
            dt { "Traffic" } dd { "↑ {size(device.bytes_up)} · ↓ {size(device.bytes_down)}" }
        }
        section { class: "hardware-device-section", h2 { "Access" }
            if device.attachments.is_empty() { p { class: "muted", "No VM grants." } }
            for vm in &device.attachments { p { Link { to: format!("/vms/{}/hardware", vm.vm_id), "{vm.vm_name}" } " · {labels::access(vm.access)}" } }
        }
        if auth.is_admin() { section { class: "hardware-device-section hardware-editor", h2 { "Device settings" }
            form { onsubmit: { let device = device.clone(); move |event| {
                event.prevent_default(); if busy() { return; }
                if let Err(message) = firemage_wire::ensure_alias_change("hardware alias", &alias(), Some(&device.alias)) { error.set(message.to_string()); return; }
                let body = HardwareRename { revision: device.revision, alias: alias() }; let id = device.id;
                busy.set(true); error.set(String::new());
                spawn(async move { match api::mutate::<_, HardwareDevice>("PUT", &format!("/v1/hardware/devices/{id}"), &body, &auth.csrf()).await {
                    Ok(_) => onchanged.call(()), Err(message) => error.set(message),
                } busy.set(false); });
            } },
                Field { label: "Alias", id: "hardware-device-alias", value: alias, required: true, disabled: busy() }
                AliasHint { kind: "hardware alias", value: alias(), previous: device.alias.clone() }
                div { class: "actions", button { r#type: "submit", disabled: busy(), "Save alias" }
                    button { class: "danger subtle", r#type: "button", disabled: busy() || !device.attachments.is_empty(), onclick: move |_| deleting.set(true), "Remove device" }
                }
                p { class: "small muted", "Alias changes apply now. Withdraw every grant before removing a device." }
            }
        } }
        Events { device: Some(device.id) }
        if deleting() { Confirm { title: "Remove device?", description: "Removes this enrolled identity from Firemage. It does not unpair or change the device on the host.", label: "Remove device",
            onclose: move |_| deleting.set(false), onconfirm: move |_| {
                let path = format!("/v1/hardware/devices/{}?revision={}", device.id, device.revision);
                deleting.set(false); busy.set(true); error.set(String::new());
                spawn(async move { match request("DELETE", &path, None, &auth.csrf()).await {
                    Ok(_) => firemage_webui_routes::navigate_hardware(tab), Err(message) => error.set(message),
                } busy.set(false); });
            },
        } }
    }
}
