use dioxus::prelude::*;
use firemage_webui_component_controls::{Modal, Notice, VmUpdateHint, is_vm_update_allowed};
use firemage_webui_provider_api::{encode, request, text, use_vm_edit_source, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub fn VmServiceEditor(vm: Value, onclose: EventHandler<()>, onsaved: EventHandler<()>) -> Element {
    let auth = use_auth();
    let vm = use_vm_edit_source(&vm);
    let value = use_signal(|| crate::from_spec(&vm["spec"]));
    let mut updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit = is_vm_update_allowed(&vm, &status, "services");
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! {
        Modal { title: "Configure service attachments", onclose: move |_| if !busy() { onclose.call(()); },
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() || !can_edit { return; }
                if let Err(message) = firemage_wire::validate_service_attachments(&value.read()) {
                    error.set(message.to_string()); return;
                }
                let body = json!({"services":value(), "expected":crate::from_spec(&vm["spec"])});
                let path = format!("/v1/vms/{}/services", encode(&text(&vm, "id")));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request("PUT", &path, Some(body), &auth.csrf()).await {
                        Ok(_) => onsaved.call(()),
                        Err(message) => { error.set(message); updates.restart(); }
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                VmUpdateHint { vm: vm.clone(), status, field: "services" }
                p { class: "small muted", "Removing a route closes its existing connections." }
                fieldset { disabled: busy() || !can_edit,
                    crate::ServiceFields { value, vm_id: text(&vm, "id") }
                }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || !can_edit,
                        if busy() { "Applying…" } else { "Save attachments" }
                    }
                }
            }
        }
    }
}
