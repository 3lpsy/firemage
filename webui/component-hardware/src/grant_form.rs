use crate::prerequisites::{RawUsbHint, is_grant_supported};
use crate::{api, labels};
use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::{Notice, is_vm_stable, is_vm_stopped};
use firemage_webui_component_layout::{FormActions, FormHeading, FormPage};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;
use uuid::Uuid;

#[component]
pub(crate) fn GrantForm(
    vm: Value,
    initial: VmHardware,
    devices: Vec<HardwareDevice>,
    grant_id: Option<Uuid>,
    device_id: Option<Uuid>,
    back: String,
    heading: FormHeading,
    picker: Element,
) -> Element {
    let auth = use_auth();
    let mut baseline = use_signal(|| initial.clone());
    let current = baseline();
    let grant = grant_id
        .and_then(|id| current.desired.grants.iter().find(|grant| grant.id == id))
        .cloned();
    let selected = grant.as_ref().map(|grant| grant.device).or(device_id);
    let mut device = use_signal(|| selected.map(|id| id.to_string()).unwrap_or_default());
    let mut access = use_signal(|| {
        grant.as_ref().map(|grant| grant.access).unwrap_or_else(|| {
            devices
                .iter()
                .find(|device| Some(device.id) == selected)
                .map_or(HardwareAccess::Observe, |device| {
                    labels::default_access(&device.identity)
                })
        })
    });
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut refreshed = use_signal(|| false);
    let chosen = devices
        .iter()
        .find(|row| row.id.to_string() == device())
        .cloned();
    let available: Vec<_> = devices
        .iter()
        .filter(|row| {
            Some(row.id) == selected
                || !current
                    .desired
                    .grants
                    .iter()
                    .any(|grant| grant.device == row.id)
        })
        .cloned()
        .collect();
    let supported = is_grant_supported(&vm, &current, access());
    let stable = is_vm_stable(&vm);
    let missing_grant = grant_id.is_some() && grant.is_none();
    let granted_access = grant.as_ref().map(|grant| grant.access);
    let actions = FormActions {
        submit: if busy() { "Applying…" } else { "Save access" }.into(),
        busy: busy(),
        blocked: !supported || !stable || missing_grant || device().is_empty(),
        ..FormActions::default()
    };
    rsx! {
        FormPage { class: "hardware-editor", heading, error, actions,
            oncancel: move |_| firemage_webui_routes::leave(&back),
            onsubmit: move |_| {
            if busy() { return; }
            let selected: Uuid = match device().parse() { Ok(id) => id, Err(_) => { error.set("Choose a device.".into()); return; } };
            let current = baseline();
            let mut desired = current.desired.clone();
            if let Some(id) = grant_id {
                let Some(grant) = desired.grants.iter_mut().find(|grant| grant.id == id) else { error.set("This grant no longer exists. Return to the VM to review its access.".into()); return; };
                grant.access = access();
            } else {
                if desired.grants.iter().any(|grant| grant.device == selected) { error.set("This device already has access. Return to the VM to edit its grant.".into()); return; }
                desired.grants.push(HardwareGrant { id: Uuid::new_v4(), device: selected, access: access() });
            }
            if !auth.is_admin() && let Err(message) = desired.ensure_withdrawal_from(&current.desired) { error.set(message.to_string()); return; }
            let update = HardwareUpdate { revision: current.revision, desired };
            let vm_id = current.vm_id;
            busy.set(true); error.set(String::new()); refreshed.set(false);
            spawn(async move {
                match api::update(vm_id, &update, &auth.csrf()).await {
                    Ok(_) => firemage_webui_routes::navigate_vm_tab(&vm_id.to_string(), firemage_webui_routes::VmTab::Hardware, None),
                    Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            {picker}
            if !error().is_empty() || (access() == HardwareAccess::RawUsb && !is_vm_stopped(&vm)
                && current.raw_usb.as_ref().is_none_or(|capability| capability.state != HardwareState::Present)) {
                button { r#type: "button", disabled: busy(), onclick: move |_| {
                    busy.set(true);
                    let vm_id = baseline().vm_id;
                    spawn(async move {
                        match api::vm(vm_id).await {
                            Ok(value) => { baseline.set(value); error.set(String::new()); refreshed.set(true); }
                            Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                }, "Refresh current access" }
            }
            if refreshed() { p { class: "notice", "Latest access loaded. Your draft is preserved; review and save." } }
            if missing_grant { Notice { message: "This grant no longer exists. Return to the VM and refresh." } }
            if !vm["spec"]["socket"].is_null() { p { class: "notice", "Hardware access requires a VM managed by Firemage." } }
            else if access().is_network_service() && !supported { p { class: "notice", "usbmuxd and Bluetooth require a managed network. Changing the VM network requires a restart." } }
            if !stable { p { class: "notice", "Wait for the VM's current operation to finish." } }
            fieldset { class: "bare-fieldset", disabled: missing_grant,
                div { class: "field", label { r#for: "hardware-device", "Device" }
                    firemage_webui_component_controls::ResourceSelect { id: "hardware-device", value: device(), disabled: grant_id.is_some(), placeholder: "Choose an enrolled device",
                        options: available.iter().map(|row|(row.id.to_string(),format!("{} · {}",row.alias,labels::identity(&row.identity)))).collect(),
                        onchange: move |next| {
                            access.set(devices.iter().find(|row|row.id.to_string()==next).map_or(HardwareAccess::Observe,|row|labels::default_access(&row.identity)));
                            device.set(next);
                        },
                    }
                }
                if let Some(row) = chosen {
                    label { class: "field", r#for: "hardware-access", span { "Access" }
                        select { id: "hardware-access", value: labels::access_value(access()), onchange: move |event| {
                            if let Ok(value) = labels::parse_access(&event.value()) { access.set(value); }
                        },
                            if row.identity.method() == HardwareMethod::Bluetooth {
                                option { value: "observe", selected: access() == HardwareAccess::Observe, "Observe" }
                                if auth.is_admin() || granted_access == Some(HardwareAccess::Device) { option { value: "device", selected: access() == HardwareAccess::Device, "Device access" } }
                            } else {
                                option { value: labels::access_value(labels::default_access(&row.identity)), selected: true, "{labels::method(row.identity.method())}" }
                            }
                        }
                    }
                    p { class: "hardware-disclosure", "{labels::disclosure(access())}" }
                    if row.lifetime == HardwareLifetime::Temporary { p { class: "notice", "{labels::lifetime(row.lifetime)}" } }
                    if row.lifetime == HardwareLifetime::Temporary && row.identity.method() == HardwareMethod::Bluetooth { p { class: "small muted", "Pairing does not renew this grant." } }
                    p { class: "small muted", "Device: {labels::state(row.state)}" }
                }
                if access() == HardwareAccess::RawUsb { RawUsbHint { vm: vm.clone(), status: current.clone() } }
                else if is_vm_stopped(&vm) { p { class: "small muted", "Applies on next start. Set the client environment shown on the VM's Hardware tab in the guest process that uses the device." } }
                else { p { class: "small muted", "Applies now. Existing connections may close; reconnect the client. New guest sessions get the client settings; running processes keep theirs." } }
            }
        }
    }
}
