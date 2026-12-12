use crate::prerequisites::RawUsbHint;
use crate::{Events, api, labels};
use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::text;
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;
use uuid::Uuid;

#[component]
pub fn VmHardwareView(
    vm: Value,
    #[props(default)] run: Option<String>,
    #[props(default)] historical: bool,
) -> Element {
    let auth = use_auth();
    let pagination = use_pagination(text(&vm, "id"));
    let id = text(&vm, "id").parse::<Uuid>().ok();
    let mut refresh = use_signal(|| 0);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut revoking = use_signal(|| None::<HardwareGrant>);
    let status = use_resource(move || {
        let _ = refresh();
        async move { api::vm(id.ok_or("Invalid VM identifier")?).await }
    });
    let mut cached = use_signal(|| None::<VmHardware>);
    use_effect(move || {
        if let Some(Ok(value)) = status.read().as_ref() {
            cached.set(Some(value.clone()));
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !status.pending() {
                refresh += 1;
            }
        }
    });
    let historic = historical;
    let stable = is_vm_stable(&vm);
    let managed = vm["spec"]["socket"].is_null();
    rsx! {
        style { {crate::STYLE} }
        SectionHeading { title: "Hardware",
            IconButton { icon: "refresh", label: "Refresh hardware", onclick: move |_| refresh += 1 }
            if auth.is_admin() && !historic && managed && stable { Link { class: "button primary", to: format!("/hardware/grants/new/vm/{}", text(&vm, "id")), "Grant access" } }
        }
        Notice { message: error() }
        if let Some(Err(message)) = status.read().as_ref() { Notice { message: message.clone() } }
        if historic { p { class: "small muted", "Activity is scoped to this run. Manage current access from the VM's latest Hardware tab." } }
        else if !managed { p { class: "notice", "Hardware access requires a VM managed by Firemage." } }
        else { p { class: "small muted", "Revoking access disconnects the affected device immediately. Reconnect clients after a device or backend interruption." } }
        if let Some(value) = cached() {
            if let Some(message) = &value.error { Notice { message: message.clone() } }
            if value.pending { p { class: "notice", "Some hardware access is pending. Check each device below for its current status." } }
            if !historic {
                if managed && (value.raw_usb.as_ref().is_some_and(|row| row.state != HardwareState::Disabled) || value.desired.grants.iter().any(|grant| grant.access == HardwareAccess::RawUsb)) {
                    RawUsbHint { vm: vm.clone(), status: value.clone() }
                }
                if managed && !vm["spec"]["network"].is_object() { p { class: "small muted", "Raw USB works without a VM network. usbmuxd and Bluetooth require a managed network; changing the VM network requires a restart." } }
                div { class: "hardware-metrics",
                    span { "{value.active_connections} connections" }
                    span { "↑ {size(value.bytes_up)}" } span { "↓ {size(value.bytes_down)}" }
                }
                label { class: "switch-row", span { "Record hardware traffic metadata" }
                    input { id: "hardware-recording", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: value.desired.recording,
                        disabled: busy() || !stable,
                        onchange: { let value = value.clone(); move |event: FormEvent| {
                            let mut desired = value.desired.clone(); desired.recording = event.checked();
                            let update = HardwareUpdate { revision: value.revision, desired }; let id = value.vm_id;
                            busy.set(true); error.set(String::new());
                            spawn(async move { match api::update(id, &update, &auth.csrf()).await { Ok(_) => refresh += 1, Err(message) => error.set(message) } busy.set(false); });
                        } },
                    }
                }
                if value.desired.grants.is_empty() { p { class: "muted", "No hardware access granted." } }
                else { div { class: "hardware-table", table {
                    thead { tr { th { "Device" } th { "Access" } th { "State" } th { "" } } }
                    tbody { for grant in pagination.slice(&value.desired.grants) {
                        { let device = value.devices.iter().find(|device| device.id == grant.device); let revoke = grant.clone(); rsx! { tr {
                            td { Link { to: format!("/hardware/devices/{}", grant.device), "{device.map(|device| device.alias.as_str()).unwrap_or(\"Unavailable device\")}" }
                                if let Some(device) = device { div { class: "mono small hardware-identity", "{labels::identity(&device.identity)}" } }
                            }
                            td { "{labels::access(grant.access)}"
                                if device.is_some_and(|device| device.lifetime == HardwareLifetime::Temporary) { div { class: "small muted", "Temporary" } }
                            }
                            td { if let Some(device) = device {
                                span { class: "status status-{labels::state_class(device.state)}", span { class: "status-dot" } "{labels::state(device.state)}" }
                                if let Some(message) = &device.error { div { class: "small", "{message}" } }
                            } }
                            td { class: "actions",
                                Link { class: "button", to: format!("/hardware/grants/{}/{}", value.vm_id, grant.id), "Edit" }
                                button { class: "danger subtle", disabled: busy() || !stable, onclick: move |_| revoking.set(Some(revoke.clone())), "Revoke" }
                            }
                        } } }
                    } }
                } } }
                Pager { pagination, total: value.desired.grants.len(), label: "Hardware grant pages" }
                if !value.endpoints.environment().is_empty() {
                    section { class: "hardware-settings",
                        div { class: "heading compact", h3 { "Guest client settings" }
                            CopyButton { source: CopySource::Text(environment(&value.endpoints)), label: "Copy hardware environment settings" }
                        }
                        pre { class: "console", "{environment(&value.endpoints)}" }
                        p { class: "small muted", "New guest sessions get these automatically; running processes keep their environment until restart. Endpoints stay reserved for this VM." }
                    }
                }
            }
        } else { p { class: "muted", "Loading hardware…" } }
        Events { vm: id, run: run.as_deref().and_then(|run| run.parse().ok()) }
        if let Some(grant) = revoking() { Confirm {
            title: "Revoke hardware access?", description: if grant.access == HardwareAccess::RawUsb {
                "Disconnects the USB device from this VM immediately and restores its host driver when the device is still present. Safely unmount guest storage first."
            } else { "Closes this VM's connections to the device immediately. Credentials or data already copied by the guest remain there." }, label: "Revoke access",
            onclose: move |_| revoking.set(None), onconfirm: move |_| {
                let Some(value) = cached() else { return; };
                let mut desired = value.desired; desired.grants.retain(|row| row.id != grant.id);
                let update = HardwareUpdate { revision: value.revision, desired };
                revoking.set(None); busy.set(true); error.set(String::new());
                spawn(async move { match api::update(value.vm_id, &update, &auth.csrf()).await { Ok(_) => refresh += 1, Err(message) => error.set(message) } busy.set(false); });
            },
        } }
    }
}

fn environment(endpoints: &HardwareEndpoints) -> String {
    endpoints
        .environment()
        .into_iter()
        .map(|(name, value)| format!("export {name}='{value}'"))
        .collect::<Vec<_>>()
        .join("\n")
}
