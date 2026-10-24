use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Field, Notice, VmUpdateHint, is_vm_stopped, is_vm_update_allowed,
};
use firemage_webui_provider_api::{encode, get, text};

#[component]
pub fn NetworkFields(
    fields: Fields,
    vm_id: String,
    vm: serde_json::Value,
    updates: serde_json::Value,
) -> Element {
    let active = vm["id"].is_string() && !is_vm_stopped(&vm);
    let monitoring_disabled = active && !is_vm_update_allowed(&vm, &updates, "monitoring");
    let Fields {
        mut network,
        mut address,
        mut address6,
        mut mac,
        mut monitoring,
        ..
    } = fields;
    let networks = use_resource(|| async { get("/v1/networks").await });
    use_effect(move || {
        let reference = network();
        if let Some(Ok(rows)) = networks.read().as_ref()
            && let Some(rows) = rows.as_array()
            && !rows.iter().any(|row| text(row, "id") == reference)
            && let Some(row) = rows.iter().find(|row| text(row, "name") == reference)
        {
            network.set(text(row, "id"));
        }
    });
    let suggestion = use_resource(move || {
        let network = network();
        let vm_id = vm_id.clone();
        async move {
            if network.is_empty() {
                return Ok(None);
            }
            let query = if vm_id.is_empty() {
                String::new()
            } else {
                format!("?vm={}", encode(&vm_id))
            };
            get(&format!(
                "/v1/networks/{}/suggestion{query}",
                encode(&network)
            ))
            .await
            .map(Some)
        }
    });
    use_effect(move || {
        if let Some(Ok(Some(value))) = suggestion.read().as_ref() {
            if text(value, "network") != network() {
                return;
            }
            if address.peek().is_empty() {
                address.set(text(value, "address"));
            }
            if address6.peek().is_empty() {
                address6.set(text(value, "address6"));
            }
            if mac.peek().is_empty() {
                mac.set(text(value, "mac"));
            }
        }
    });
    let selected = networks
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .and_then(|value| value.as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| text(row, "id") == network() || text(row, "name") == network())
        })
        .cloned();
    let ipv4 = selected
        .as_ref()
        .map(|row| row["subnet"].is_string())
        .unwrap_or(address6().is_empty());
    let ipv6 = selected
        .as_ref()
        .is_some_and(|row| row["subnet6"].is_string());
    rsx! {
        div { class: "field", label { r#for: "vm-network", "Network" }
            firemage_webui_component_controls::ResourceSelect { id: "vm-network", value: network(), disabled: active, placeholder: "No network",
                options: networks.read().as_ref().and_then(|r| r.as_ref().ok()).and_then(serde_json::Value::as_array).into_iter().flatten().map(|row| (text(row, "id"), text(row, "name"))).collect(),
                onchange: move |id| { network.set(id); address.set(String::new()); address6.set(String::new()); mac.set(String::new()); },
            }
        }
        VmUpdateHint { vm: vm.clone(), field: "network", restart: true }
        if !network().is_empty() {
            if let Some(Err(error)) = suggestion.read().as_ref() { Notice { message: error.clone() } }
            div { class: "form-grid",
                if ipv4 || !address().is_empty() {
                    Field { label: "Guest IPv4 address", id: "vm-address", value: address, required: ipv4, disabled: active }
                }
                if ipv6 || !address6().is_empty() {
                    Field { label: "Guest IPv6 address", id: "vm-address6", value: address6, required: ipv6, disabled: active }
                }
                Field { label: "MAC address", id: "vm-mac", value: mac, disabled: active }
            }
            p { class: "small muted", "Each enabled family needs a guest address. Available addresses are filled in from the selected network; you can change them." }
            if selected.is_some() && !ipv4 && !address().is_empty() {
                p { class: "notice error", "This network has no IPv4. Clear the IPv4 address or choose another network." }
            }
            if selected.is_some() && !ipv6 && !address6().is_empty() {
                p { class: "notice error", "This network has no IPv6. Clear the IPv6 address or choose another network." }
            }
            VmUpdateHint { vm: vm.clone(), status: updates, field: "monitoring" }
            fieldset { disabled: monitoring_disabled, legend { "Monitoring" }
                div { class: "radio-group", role: "radiogroup", "aria-label": "Monitoring",
                    for (value, label) in [("off", "Off"), ("metadata", "Metadata"), ("pcap", "Metadata + pcap")] {
                        label { input { r#type: "radio", name: "vm-monitoring", id: "vm-monitoring-{value}", value, checked: monitoring() == value,
                            onchange: move |_| monitoring.set(value.into()) } "{label}" }
                    }
                }
            }
            p { class: "small muted", "Records flows, proxy requests and denied traffic for this VM. Pcap keeps the first 128 bytes of each frame." }
        } else {
            p { class: "small muted", "No network interface or guest IP address will be configured." }
        }
    }
}
