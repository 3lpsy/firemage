use crate::{CredentialPicker, common};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Modal, Notice};
use firemage_webui_provider_api::encode;
use firemage_wire::{ManagedIdentity, VmIdentityBindings};

#[component]
pub fn Grant(
    identity: ManagedIdentity,
    onclose: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    let mut vm_id = use_signal(String::new);
    let bindings = use_resource(move || {
        let id = vm_id();
        async move {
            if id.is_empty() {
                return Ok(None);
            }
            common::fetch::<VmIdentityBindings>(&format!("/v1/vms/{}/identities", encode(&id)))
                .await
                .map(|current| Some((id, current)))
        }
    });
    let result = bindings.read().clone();
    rsx! { Modal { title: "Grant credential access", onclose,
        CredentialPicker { id: "grant-vm", label: "VM", endpoint: "/v1/vms/page", value: vm_id(), required: true, onchange: move |id|vm_id.set(id) }
        match result {
            Some(Ok(Some((fetched_id, current)))) if fetched_id == vm_id() && !bindings.pending() => rsx! { super::editor::BindingForm { key: "{vm_id}", vm_id: vm_id(), current, identity, onclose, onchanged } },
            Some(Err(message)) => rsx! { Notice { message } },
            _ => rsx! {},
        }
    } }
}
