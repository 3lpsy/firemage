use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::update_vm;
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub fn MemoryManagementFields(
    mut enabled: Signal<bool>,
    #[props(default)] disabled: bool,
) -> Element {
    rsx! {
        label { class: "switch-row", span { "Return unused memory to host" }
            input { id: "vm-memory-reclaim", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: enabled(), disabled,
                onchange: move |event| enabled.set(event.checked()) }
        }
        p { class: "small muted", "The guest keeps its configured memory size. Its kernel reports unused pages so the host can reclaim them." }
        p { class: "small muted", "Requires a kernel with virtio balloon and free-page reporting support. No Firemage guest agent is required." }
    }
}

#[component]
pub fn MemoryManagement(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let configured = vm["spec"]["memory_management"]["reclaim"] == true;
    let mut enabled = use_signal(|| configured);
    let mut editing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let can_edit = is_vm_stopped(&vm) && vm["spec"]["socket"].is_null();
    rsx! {
        div { class: "heading compact vm-tab-heading", h3 { "Memory Management" }
            if auth.is_admin() { button { disabled: !can_edit, onclick: move |_| { enabled.set(configured); error.set(String::new()); editing.set(true); }, "Configure memory" } }
        }
        dl { class: "key-values",
            dt { "Guest memory" } dd { r#"{vm["spec"]["memory_mib"]} MiB"# }
            dt { "Return unused memory to host" } dd { if configured { "Enabled" } else { "Disabled" } }
        }
        if configured { p { "Reclaim is configured. The guest kernel must support virtio balloon free-page reporting for memory to be returned." } }
        p { class: "small muted", "This feature does not require the Firemage guest agent. Changes require the VM to be stopped." }
        if editing() { Modal { title: "Memory Management", onclose: move |_| editing.set(false),
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() { return; }
                let vm = vm.clone();
                let mut spec = vm["spec"].clone();
                spec["memory_management"] = json!({"reclaim": enabled()});
                busy.set(true); error.set(String::new());
                spawn(async move { match update_vm(&vm, spec, &auth.csrf()).await {
                    Ok(_) => { editing.set(false); onchanged.call(()); }, Err(message) => error.set(message),
                } busy.set(false); });
            },
                MemoryManagementFields { enabled, disabled: busy() }
                Notice { message: error() }
                div { class: "actions end", button { r#type: "button", onclick: move |_| editing.set(false), "Cancel" } button { class: "primary", r#type: "submit", disabled: busy(), "Save" } }
            }
        } }
    }
}
