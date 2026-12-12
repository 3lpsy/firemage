use crate::{MountFields, apply, from_spec};
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Modal, Notice, VmUpdateHint, is_vm_stopped, is_vm_update_allowed,
};
use firemage_webui_provider_api::{encode, request, text, use_vm_edit_source, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn MountEditor(vm: Value, onclose: EventHandler<()>, onsaved: EventHandler<()>) -> Element {
    let auth = use_auth();
    let vm = use_vm_edit_source(&vm);
    let mut updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit = is_vm_update_allowed(&vm, &status, "mounts");
    let can_save = can_edit || is_vm_update_allowed(&vm, &status, "mounts.startup");
    let active = !is_vm_stopped(&vm);
    let forms = use_signal(|| from_spec(&vm["spec"]));
    let managed_init = use_signal(|| vm["spec"]["mount_init"] == "managed-v1");
    let custom_image = vm["spec"]["rootfs"]["kind"] != "oci";
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! {
        Modal { title: "Configure VM mounts", onclose: move |_| if !busy() { onclose.call(()); },
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() || !can_save { return; }
                let mut spec = vm["spec"].clone();
                let result = apply(&mut spec, &forms.read(), managed_init()).and_then(|()| {
                    let typed: firemage_wire::VmSpec = serde_json::from_value(spec.clone()).map_err(|error|error.to_string())?;
                    typed.validate().map_err(|error|error.to_string())
                });
                if let Err(message) = result { error.set(message); return; }
                let body = serde_json::json!({"mounts":spec["mounts"], "managed_init":managed_init(),
                    "expected":{"mounts":vm["spec"].get("mounts").cloned().unwrap_or_else(||serde_json::json!([])),"mount_init":vm["spec"]["mount_init"]}});
                let path = format!("/v1/vms/{}/mounts",encode(&text(&vm,"id")));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request("PUT", &path, Some(body), &auth.csrf()).await {
                        Ok(_) => onsaved.call(()), Err(message) => { error.set(message); updates.restart(); },
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                VmUpdateHint { vm: vm.clone(), status, field: if can_edit { "mounts" } else { "mounts.startup" } }
                if active { p { class: "small muted", "Startup applies on the next boot. Live path, direction and permission changes pause the workload while files synchronize." } }
                fieldset { disabled: busy() || !can_save, MountFields { value: forms, managed_init, custom_image, init_disabled: active, data_disabled: !can_edit, read_only_locked: active } }
                div { class: "actions end", button { r#type: "button", disabled: busy(), onclick: move |_|onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || !can_save, if busy() { "Saving…" } else { "Save mounts" } }
                }
            }
        }
    }
}
