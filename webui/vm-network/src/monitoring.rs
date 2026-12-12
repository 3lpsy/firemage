use dioxus::prelude::*;
use firemage_webui_component_controls::{Info, Notice, VmUpdateHint, is_vm_update_allowed};
use firemage_webui_provider_api::{encode, request, text, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub fn Monitoring(vm: Value, summary: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit =
        summary["enabled"].is_boolean() && is_vm_update_allowed(&vm, &status, "monitoring");
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let level = if summary["enabled"] == true {
        summary["level"].as_str().unwrap_or("metadata")
    } else {
        "off"
    };
    rsx! {
        div { class: "network-monitoring-controls",
            div { class: "actions wrap",
                span { class: "inline-info",
                    label { r#for: "network-monitoring-level", "Monitoring" }
                    Info { title: "Live monitoring",
                        p { "Changing monitoring preserves recorded history and existing connections. Packet capture starts immediately; request and WebSocket details begin with new requests and upgrades." }
                        p { "For Jobs, this changes the active run and the next run's default. Completed runs retain their own monitoring history." }
                    }
                }
                select { id: "network-monitoring-level", value: level, disabled: busy() || !can_edit || !auth.is_admin(),
                    onchange: move |event| {
                        let selected = event.value();
                        if busy() || !can_edit || !auth.is_admin() { return; }
                        let path = format!("/v1/vms/{}/monitoring", encode(&text(&vm, "id")));
                        let monitoring = if selected == "off" { json!({"network":false,"level":"metadata"}) }
                            else { json!({"network":true,"level":selected}) };
                        busy.set(true); error.set(String::new());
                        spawn(async move {
                            match request("PATCH", &path, Some(monitoring), &auth.csrf()).await {
                                Ok(_) => onchanged.call(()),
                                Err(message) => { error.set(message); onchanged.call(()); }
                            }
                            busy.set(false); updates.restart();
                        });
                    },
                    option { value: "off", selected: level == "off", "Off" }
                    option { value: "metadata", selected: level == "metadata", "Metadata" }
                    option { value: "pcap", selected: level == "pcap", "Metadata + pcap" }
                }
                if busy() { span { role: "status", class: "small muted", "Applying…" } }
            }
            VmUpdateHint { vm: vm.clone(), status, field: "monitoring" }
            Notice { message: error() }
            if let Some(Err(message)) = updates.read().as_ref() { Notice { message: message.clone() } }
        }
    }
}
