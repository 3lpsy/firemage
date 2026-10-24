//! Shared full-page VM definition form and draft-only section editors.
mod draft;
mod egress;
mod extra_editor;
mod fields;
mod guest_agent;
mod guided;
mod kernel;
mod load;
mod machine;
mod merge;
mod network;
mod registry;
mod registry_fields;
mod sections;
mod spec;
mod state;
mod storage;
mod storage_connections;
mod subeditors;
mod tabs;
mod workload;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::{Crumb, FormActions, FormHeading, FormPage};
use firemage_webui_component_layout::{DraftLeaveConfirm, use_draft_guard};
use firemage_webui_provider_api::{request_if_match, text, use_vm_edit_source, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn VmEditor(
    #[props(default)] vm: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<String>,
) -> Element {
    let auth = use_auth();
    let vm = use_vm_edit_source(&vm);
    let mut updates = use_vm_updates(&vm);
    let update_status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let revision = vm["spec_revision"].as_str().map(str::to_owned);
    let active = vm["id"].is_string() && !is_vm_stopped(&vm);
    let existing = vm["id"].as_str().map(str::to_owned);
    let initial = vm["spec"].clone();
    let mut fields = state::use_fields(&initial);
    let mut hardware =
        firemage_webui_view_boot::use_raw_usb_requirement(existing.as_deref().unwrap_or_default());
    use_effect(move || {
        if let Some(Ok(required)) = hardware.read().as_ref() {
            fields.raw_usb.set(*required);
        }
    });
    let hardware_ready = matches!(hardware.read().as_ref(), Some(Ok(_)));
    let mut base = use_signal(|| initial.clone());
    let mut advanced = use_signal(|| false);
    let mut toml_text = use_signal(|| spec::to_toml(&initial).unwrap_or_default());
    let mut generated_toml = use_signal(String::new);
    let mut pending_toml = use_signal(|| false);
    let toml_error = use_memo(move || {
        if advanced() {
            tabs::parse(&toml_text()).err().unwrap_or_default()
        } else {
            String::new()
        }
    });
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut policy_creating = use_signal(|| false);
    let mut subeditor = use_signal(|| None::<(String, Value)>);
    let is_existing = existing.is_some();
    let stable = !is_existing || is_vm_stable(&vm);
    let vm_id = existing.clone().unwrap_or_default();
    let dirty = state::use_dirty(
        fields,
        base,
        toml_text,
        advanced,
        pending_toml,
        generated_toml,
    );
    let guard = use_draft_guard(dirty, onclose);
    let onconfigure = move |kind: String| {
        if kind == "egress" {
            policy_creating.set(true);
            firemage_webui_component_layout::scroll_to_top();
            return;
        }
        match fields.value(&base(), true) {
            Ok(value) => {
                subeditor.set(Some((kind, value)));
                error.set(String::new());
            }
            Err(message) => error.set(message),
        }
    };
    if policy_creating() {
        return rsx! { DraftLeaveConfirm { guard, name: "Virtual machine" } firemage_webui_view_egress::PolicyEditor { selecting: true,
            onclose: move |_| policy_creating.set(false),
            onsaved: move |policy: Value| {
                let mut value = base();
                if !value.is_object() { value = serde_json::json!({}); }
                firemage_webui_view_egress::append_policy(&mut value, policy["id"].as_str().unwrap_or_default());
                value.as_object_mut().unwrap().remove("egress");
                base.set(value); policy_creating.set(false);
            },
        } };
    }
    let heading = FormHeading {
        crumbs: if is_existing {
            vec![
                Crumb::link("Virtual machines", "#vms"),
                Crumb::link(text(&vm["spec"], "name"), format!("#vms/{vm_id}")),
            ]
        } else {
            vec![Crumb::link("Virtual machines", "#vms")]
        },
        current: if is_existing { "Edit" } else { "Create" }.into(),
        title: if is_existing {
            "Edit virtual machine"
        } else {
            "Create virtual machine"
        }
        .into(),
    };
    let hint = if active {
        "Supported changes apply now. Stop the VM to change fields marked Requires restart."
    } else if is_existing {
        "Boot settings apply on the next start."
    } else {
        "Creates a definition. Start the VM separately."
    };
    let submit = if busy() {
        "Saving…"
    } else if is_existing {
        "Save configuration"
    } else {
        "Create VM"
    };
    let actions = FormActions {
        hint: hint.into(),
        submit: submit.into(),
        busy: busy(),
        blocked: !stable
            || !hardware_ready
            || (!advanced() && pending_toml())
            || !update_status["operation"].is_null(),
    };
    rsx! {
        DraftLeaveConfirm { guard, name: "Virtual machine" }
        FormPage { class: "vm-editor-page", heading, error, actions,
            sections: if advanced() { Vec::new() } else { sections::SECTIONS.to_vec() },
            index_label: "VM configuration sections",
            disabled: busy() || !stable,
            oncancel: move |_| guard.close(),
            onsubmit: move |_| {
                if busy() || !stable || !hardware_ready || (!advanced() && pending_toml()) { return; }
                let value = if advanced() { toml::from_str::<Value>(&toml_text()).map_err(|e| e.to_string()) } else { fields.value(&base(), false) };
                let value = match value.and_then(|value| draft::validate(value, &initial)) {
                    Ok(value) => value, Err(message) => { error.set(message); return; }
                };
                if (fields.raw_usb)() && !serde_json::from_value::<firemage_wire::VmSpec>(value.clone()).is_ok_and(|spec| spec.is_provisioned()) {
                    error.set("Raw USB requires the guest agent. Enable guest_agent or remove raw USB access in Hardware.".into());
                    return;
                }
                let path = existing.as_ref().map(|id| format!("/v1/vms/{id}")).unwrap_or("/v1/vms".into());
                let revision = revision.clone();
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request_if_match(if is_existing { "PUT" } else { "POST" }, &path, Some(value), &auth.csrf(), revision.as_deref()).await {
                        Ok(saved) => { guard.saved(); onsaved.call(text(&saved, "id")); },
                        Err(message) => { error.set(message); updates.restart(); },
                    }
                    busy.set(false);
                });
            },
            tabs: rsx! {
                if let Some(Err(message)) = hardware.read().as_ref() { p { class: "notice", "Could not check hardware requirements: {message}" } button { r#type: "button", onclick: move |_| hardware.restart(), "Retry hardware check" } }
                div { class: "tabs form-page-tabs",
                    button { r#type: "button", class: if !advanced() { "active" } else { "" }, disabled: busy(),
                        onclick: move |_| {
                            if advanced() {
                                match tabs::guided_value(&toml_text(), &generated_toml()) {
                                    Ok(value) => {
                                        if let Some(value) = value { fields.load(&value); base.set(value); }
                                        pending_toml.set(false);
                                    }
                                    Err(_) => pending_toml.set(true),
                                }
                                advanced.set(false);
                                error.set(String::new());
                            }
                        }, "Guided setup"
                    }
                    button { r#type: "button", class: if advanced() { "active" } else { "" }, disabled: busy(),
                        onclick: move |_| {
                            if !advanced() {
                                if pending_toml() { advanced.set(true); error.set(String::new()); return; }
                                match fields.value(&base(), true).and_then(|value| spec::to_toml(&value)) {
                                    Ok(text) => { generated_toml.set(text.clone()); toml_text.set(text); advanced.set(true); error.set(String::new()); }
                                    Err(message) => error.set(message),
                                }
                            }
                        }, "Full TOML"
                    }
                }
            },
            notices: rsx! {
                if !toml_error().is_empty() {
                    div { class: "notice error", role: "alert", "{toml_error}" }
                }
                if !advanced() && pending_toml() {
                    div { class: "notice error", role: "alert",
                        p { "Full TOML has errors. Its edits are kept there. Use your guided draft to discard those TOML edits." }
                        button { r#type: "button", disabled: busy(), onclick: move |_| pending_toml.set(false), "Use guided draft" }
                    }
                }
                if !stable { p { role: "status", class: "small muted", "Wait until the VM state settles before saving. Your draft is kept here." } }
                if !update_status["operation"].is_null() { p { role: "status", class: "small muted", "A VM update is pending. Return to the VM page to check progress or retry with Refresh." } }
                if let Some(Err(message)) = updates.read().as_ref() { Notice { message: message.clone() } }
            },
            if advanced() {
                Editor { label: "VM configuration", id: "vm-toml", value: toml_text, rows: 30 }
            } else {
                guided::Guided { fields, base, existing: is_existing, vm_id, vm: vm.clone(), updates: update_status.clone(), owner: vm["owner_id"].as_str().map(str::to_owned).unwrap_or_else(|| text(&auth.session.read()["user"],"id")), onconfigure }
            }
        }
        if let Some((kind, value)) = subeditor() {
            subeditors::Subeditors { kind: kind.clone(), spec: value, vm: vm.clone(),
                onclose: move |_| subeditor.set(None),
                onapply: move |value: Value| { fields.apply_section(&kind, &value); base.set(value); subeditor.set(None); },
            }
        }
    }
}
#[cfg(test)]
mod tests;
