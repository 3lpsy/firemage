use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, VmUpdateHint, is_vm_update_allowed};
use firemage_webui_provider_api::{get, text};
use serde_json::{Value, json};

#[component]
pub fn EgressFields(
    fields: Fields,
    mut base: Signal<Value>,
    oncreate: EventHandler<()>,
    owner: String,
    vm: Value,
    updates: Value,
) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let can_create = owner == text(&auth.session.read()["user"], "id");
    let networks = use_resource(|| async { get("/v1/networks").await });
    let name = (fields.network)();
    let selected = firemage_webui_view_egress::attachment_ids(&base());
    let restricted = networks
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|rows| rows.as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| text(row, "id") == name)
                .or_else(|| rows.iter().find(|row| text(row, "name") == name))
        })
        .is_some_and(|row| row["policy"]["mode"] == "firemage-only");
    rsx! {
        if restricted && (fields.mode)() != "socket" {
            VmUpdateHint { vm: vm.clone(), status: updates.clone(), field: "egress_policies" }
            fieldset { class: "bare-fieldset", disabled: vm["id"].is_string() && !is_vm_update_allowed(&vm, &updates, "egress_policies"),
            firemage_webui_view_egress::OrderedPolicies { value: selected.clone(), owner,
                onchange: move |ids:Vec<String>| { let mut value=base(); if !value.is_object(){value=json!({});} firemage_webui_view_egress::set_policies(&mut value,&ids);base.set(value); },
                oncreate: if can_create {Some(oncreate)} else {None},
            }
            }

        } else {
            p { class: "small muted", "Choose a Firemage-only network to select a controlled egress policy." }
            if !selected.is_empty() || base()["socks_listener"].is_object() {
                p { class: "small", "This draft has controlled egress settings. Choose a Firemage-only network or clear them before saving." }
                button { r#type: "button", onclick: move |_| {
                    if let Some(spec) = base.write().as_object_mut() {
                        spec.insert("egress_policies".into(), json!([]));
                        spec.remove("egress_policy");
                        spec.remove("socks_listener");
                    }
                }, "Clear controlled egress" }
            }
            if let Some(Err(message)) = networks.read().as_ref() { Notice { message: message.clone() } }
        }
    }
}
