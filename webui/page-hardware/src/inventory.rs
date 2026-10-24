use crate::observations::Observations;
use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_auth::use_auth;
use firemage_webui_view_hardware::{api, labels};

/// One inventory tab: capability, enrolled devices and observations for a single method.
#[component]
pub(crate) fn Inventory(method: HardwareMethod) -> Element {
    let auth = use_auth();
    let pagination = use_pagination(format!("{method:?}"));
    let mut refresh = use_signal(|| 0);
    let inventory = use_resource(move || {
        let _ = refresh();
        api::inventory()
    });
    rsx! {
        div { class: "heading", div { div { class: "eyebrow", "CONNECTIVITY" } h1 { "Hardware" } }
            button { class: "icon-button", "aria-label": "Refresh hardware inventory", onclick: move |_| refresh += 1, Icon { name: "refresh" } }
        }
        div { class: "tabs",
            for tab in HardwareMethod::ALL {
                button { class: if tab == method { "active" } else { "" }, onclick: move |_| firemage_webui_routes::navigate_hardware(labels::method_slug(tab)), "{labels::method(tab)}" }
            }
        }
        match inventory.read().as_ref() {
            None => rsx! { p { class: "muted", "Loading hardware…" } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            Some(Ok(value)) => {
                let value = value.for_method(method);
                let enabled = value.capabilities.iter().any(|row| row.state == HardwareState::Present);
                rsx! {
                    dl { class: "key-values",
                        for capability in &value.capabilities {
                            dt { "{labels::method(capability.method)}" }
                            dd { "{labels::state(capability.state)}"
                                if let Some(reason) = &capability.reason { span { class: "small muted", " · {reason}" } }
                            }
                        }
                    }
                    if auth.is_admin() { p { class: "small muted", "Enabling a host backend requires a host service restart. Device grants apply live when the VM supports the selected method." } }
                    p { class: "small muted", "{labels::method_summary(method)}" }
                    if value.devices.is_empty() { Empty { title: "No devices", description: if auth.is_admin() { "Enroll an observed device, then grant access to a VM." } else { "An administrator can grant your VMs access to specific devices." } } }
                    else { div { class: "hardware-table", table {
                        thead { tr { th { "Device" } th { "State" } th { "VMs" } th { "Connections / traffic" } th { "" } } }
                        tbody { for row in pagination.slice(&value.devices) { tr {
                            td { a { class: "table-link", href: "#hardware/devices/{row.id}", "{row.alias}" }
                                div { class: "mono small hardware-identity", "{labels::identity(&row.identity)}" }
                                if row.lifetime == HardwareLifetime::Temporary { div { class: "small muted", "Temporary" } }
                            }
                            td { span { class: "status status-{labels::state_class(row.state)}", span { class: "status-dot" } "{labels::state(row.state)}" }
                                if let Some(message) = &row.error { div { class: "small", "{message}" } }
                            }
                            td { if row.attachments.is_empty() { span { class: "muted", "None" } }
                                for vm in &row.attachments { div { a { href: "#vms/{vm.vm_id}/hardware", "{vm.vm_name}" } span { class: "small muted", " · {labels::access(vm.access)}" } } }
                            }
                            td { "{row.active_connections}" div { class: "small muted", "↑ {size(row.bytes_up)} · ↓ {size(row.bytes_down)}" } }
                            td { if auth.is_admin() { a { class: "button", href: "#hardware/grants/new/device/{row.id}", "Grant access" } } }
                        } } }
                    } } }
                    Pager { pagination, total: value.devices.len(), label: "Hardware pages" }
                    if auth.is_admin() { Observations { key: "{labels::method_slug(method)}", method, enabled,
                        observations: value.observations.clone(),
                        enrolled: value.devices.iter().map(|row| row.identity.clone()).collect::<Vec<_>>(),
                        onchanged: move |_| refresh += 1,
                    } }
                }
            },
        }
    }
}
