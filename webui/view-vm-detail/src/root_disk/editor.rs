use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Modal, Notice, is_vm_stopped};
use firemage_webui_provider_api::{update_vm, use_vm_edit_source};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub(super) fn GrowRootDisk(
    vm: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let vm = use_vm_edit_source(&vm);
    let current = vm["spec"]["rootfs"]["size_mib"]
        .as_u64()
        .unwrap_or_default();
    let size = use_signal(|| current.to_string());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let stopped = is_vm_stopped(&vm);
    rsx! {
        Modal { title: "Increase root disk size", onclose: move |_| if !busy() { onclose.call(()); },
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() || !stopped || !auth.is_admin() { return; }
                let spec = match super::form::with_size(&vm["spec"], &size()) {
                    Ok(spec) => spec,
                    Err(message) => { error.set(message); return; }
                };
                let vm = vm.clone();
                busy.set(true);
                error.set(String::new());
                spawn(async move {
                    match update_vm(&vm, spec, &auth.csrf()).await {
                        Ok(_) => onsaved.call(()),
                        Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                p { "Configured capacity: {current} MiB" }
                Field { label: "New capacity (MiB)", id: "root-disk-size", value: size, kind: "number", required: true, disabled: busy() || !stopped }
                p { class: "small muted", "Maximum 65536 MiB (64 GiB). The next start grows the disk and filesystem. Existing files are kept; shrinking is not supported." }
                if !stopped { p { "Stop the VM before saving a size increase." } }
                Notice { message: error() }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || !stopped, if busy() { "Saving…" } else { "Save size" } }
                }
            }
        }
    }
}
