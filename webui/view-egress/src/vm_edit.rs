use dioxus::prelude::*;
use firemage_webui_component_controls::{IconButton, Notice, SectionHeading, is_vm_update_allowed};
use firemage_webui_provider_api::{encode, get, text, update_vm, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn Edit(vm: Value, restricted: bool, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let updates = use_vm_updates(&vm);
    let capabilities = updates
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit = is_vm_update_allowed(&vm, &capabilities, "egress_policies");
    let mut selected = use_signal(|| crate::attachment_ids(&vm["spec"]));
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut success = use_signal(String::new);
    let mut source = use_signal(|| vm.clone());
    let owner = text(&vm, "owner_id");
    let reload_path = format!("/v1/vms/{}", encode(&text(&vm, "id")));
    let dirty = selected() != crate::attachment_ids(&source()["spec"]);
    if !restricted {
        return rsx! {
            SectionHeading { title: "Policy",
                IconButton { icon: "refresh", label: "Refresh egress", onclick: move |_| onchanged.call(()) }
            }
            p { class: "small muted", "Controlled egress requires a Firemage-only network." }
        };
    }
    rsx! {
        Notice { message: error() } Notice { message: success(), success: true, autoscroll: false }
        form { onsubmit: move |event| {
            event.prevent_default();
            if busy() || !can_edit || !dirty || !auth.is_admin() { return; }
            let edited = source();
            let mut body = edited["spec"].clone();
            crate::set_policies(&mut body, &selected());
            busy.set(true); error.set(String::new()); success.set(String::new());
            spawn(async move {
                match update_vm(&edited, body, &auth.csrf()).await {
                    Ok(saved) => {
                        selected.set(crate::attachment_ids(&saved["spec"]));
                        source.set(saved); success.set("Egress settings applied.".into()); onchanged.call(());
                    },
                    Err(message) => error.set(message),
                }
                busy.set(false);
            });
        },
            crate::OrderedPolicies { value: selected(), owner, disabled: busy() || !can_edit, readonly: !auth.is_admin(),
                onchange: move |value| { selected.set(value); success.set(String::new()); },
                toolbar: rsx! { button { class: "primary", r#type: "submit", disabled: busy() || !can_edit || !dirty, if busy() { "Applying…" } else { "Apply" } } },
                onrefresh: move |_| {
                    if busy() { return; }
                    let path = reload_path.clone();
                    busy.set(true);
                    spawn(async move {
                        match get(&path).await {
                            Ok(saved) => {
                                selected.set(crate::attachment_ids(&saved["spec"])); source.set(saved);
                                error.set(String::new()); success.set(String::new()); onchanged.call(());
                            }
                            Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                },
            }
        }
    }
}
