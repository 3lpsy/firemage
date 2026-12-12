use crate::CredentialPicker;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{IdentityBinding, IdentityBindingInput, ManagedIdentity, VmIdentityBindings};
use serde_json::json;

#[component]
pub fn BindingForm(
    vm_id: String,
    current: VmIdentityBindings,
    #[props(default)] selected: Option<IdentityBinding>,
    #[props(default)] identity: Option<ManagedIdentity>,
    onclose: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut identity_id = use_signal(|| {
        identity
            .as_ref()
            .map(|r| r.id.clone())
            .or_else(|| selected.as_ref().map(|b| b.input.identity_id.clone()))
            .unwrap_or_default()
    });
    let mut purpose = use_signal(|| {
        identity
            .as_ref()
            .map(|r| r.purpose.as_str())
            .or_else(|| selected.as_ref().map(|b| b.input.purpose.as_str()))
            .unwrap_or("ssh_auth")
            .to_owned()
    });
    let alias = use_signal(|| {
        selected
            .as_ref()
            .map(|b| b.input.alias.clone())
            .or_else(|| identity.as_ref().map(|r| r.alias.clone()))
            .unwrap_or_default()
    });
    let users = use_signal(|| {
        selected
            .as_ref()
            .and_then(|b| b.input.ssh.as_ref())
            .map(|s| s.remote_users.join(", "))
            .unwrap_or_default()
    });
    let mut trust = use_signal(|| {
        selected
            .as_ref()
            .and_then(|b| b.input.ssh.as_ref())
            .map(|s| s.trust_id.clone())
            .unwrap_or_default()
    });
    let mut host_bound = use_signal(|| {
        selected
            .as_ref()
            .and_then(|b| b.input.ssh.as_ref())
            .is_none_or(|s| s.require_host_bound)
    });
    let mut git = use_signal(|| selected.as_ref().is_some_and(|b| b.input.configure_git));
    let mut enabled = use_signal(|| selected.as_ref().is_none_or(|b| b.input.enabled));
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let editing = selected.is_some();
    rsx! { form { onsubmit: move |event| {
        event.prevent_default(); if busy() { return; }
        let input = json!({"identity_id":identity_id(), "alias":alias(), "purpose":purpose(), "enabled":enabled(),
            "ssh": if purpose() == "ssh_auth" { json!({"remote_users":users().split(',').map(str::trim).filter(|v|!v.is_empty()).collect::<Vec<_>>(), "trust_id":trust(), "require_host_bound":host_bound()}) } else { serde_json::Value::Null },
            "configure_git":purpose() == "git_signing" && git(),
        });
        let input = match serde_json::from_value::<IdentityBindingInput>(input) { Ok(input) => input, Err(e) => { error.set(e.to_string()); return; } };
        if let Err(e) = input.validate() { error.set(e.to_string()); return; }
        let mut bindings: Vec<_> = current.bindings.iter().filter(|b|selected.as_ref().is_none_or(|s|s.id != b.id)).map(|b|b.input.clone()).collect();
        bindings.push(input);
        let body = json!({"revision":current.revision, "bindings":bindings});
        let path = format!("/v1/vms/{}/identities", encode(&vm_id));
        busy.set(true); error.set(String::new());
        spawn(async move {
            match request("PUT", &path, Some(body), &auth.csrf()).await {
                Ok(_) => onchanged.call(()), Err(message) => error.set(message),
            }
            busy.set(false);
        });
    },
        Notice { message: error() }
        p { class: "small muted", "SSH and Git access require a managed network and guest agent. Enable the guest agent in VM settings and restart if needed." }
        label { class: "field", span { "Use" }
            select { value: purpose(), disabled: busy() || identity.is_some() || editing, onchange: move |event| { purpose.set(event.value()); identity_id.set(String::new()); },
                option { value: "ssh_auth", selected: purpose() == "ssh_auth", "SSH authentication" } option { value: "git_signing", selected: purpose() == "git_signing", "Git signing" } option { value: "https_client", selected: purpose() == "https_client", "HTTPS client certificate" }
            }
        }
        if let Some(identity) = &identity { p { "Credential: {identity.alias}" } }
        else { CredentialPicker { key: "{purpose}", id: "binding-identity", label: "Credential", endpoint: format!("/v1/identities/page?purpose={}",purpose()),
            value: identity_id(), required: true, disabled: busy() || editing, onchange: move |value|identity_id.set(value) } }
        Field { label: "Routing alias", id: "binding-alias", value: alias, required: true, disabled: busy() }
        p { class: "small muted", "Aliases select a credential. Access is restricted by VM and purpose." }
        if purpose() == "ssh_auth" {
            Field { label: "Allowed remote usernames", id: "binding-users", value: users, required: true, disabled: busy(), placeholder: "git, builder" }
            CredentialPicker { id: "binding-trust", label: "Server trust", endpoint: "/v1/server-trust/page?kind=ssh", value: trust(), required: true, disabled: busy(), onchange: move |value| trust.set(value) }
            label { class: "check", input { r#type: "checkbox", checked: host_bound(), disabled: busy(), onchange: move |event| host_bound.set(event.checked()) }
                "Require host-bound SSH authentication"
            }
            if !host_bound() { Notice { message: "The agent cannot verify the SSH destination in this mode. Username, key and certificate restrictions still apply. A guest can bypass its known-hosts checks. Firemage egress rules do not prevent misuse through a relayed agent." } }
        }
        if purpose() == "git_signing" {
            label { class: "check", input { r#type: "checkbox", checked: git(), disabled: busy(), onchange: move |event|git.set(event.checked()) }
                "Configure Git signing in the guest"
            }
            p { "Allows signatures in the Git namespace. Firemage does not verify the repository or review commit contents." }
        }
        if purpose() == "https_client" { p { "Also select this credential on an HTTPS egress rule for the exact destination. The guest receives no private key." } }
        label { class: "check", input { r#type: "checkbox", checked: enabled(), disabled: busy(), onchange: move |event|enabled.set(event.checked()) } "Enabled" }
        div { class: "actions end", button { r#type: "button", disabled: busy(), onclick: move |_|onclose.call(()), "Cancel" }
            button { r#type: "submit", class: "primary", disabled: busy(), if editing { "Save access" } else { "Grant access" } } }
    } }
}
