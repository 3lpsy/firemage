use crate::common::{self, CredentialStatus, purpose_label};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_layout::{CatalogRow, CatalogTable};
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{IdentityBinding, VmIdentityBindings};
use serde_json::{Value, json};

/// A VM's credential access. Credentials stay with their owner, so an administrator viewing another
/// owner's VM gets an explanation instead of a request the server refuses.
#[component]
pub fn VmCredentials(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    if text(&vm, "owner_id") != auth.user_id() {
        return rsx! {
            div { class: "heading compact", h3 { "Credentials" } }
            p { "Credential access for this VM is managed by its owner. Sign in as the owner to view or grant it." }
        };
    }
    rsx! { Bindings { vm, onchanged } }
}

#[component]
fn Bindings(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let vm_id = text(&vm, "id");
    let id = use_signal(|| vm_id.clone());
    let mut refresh = use_signal(|| 0u64);
    let mut expanded = use_signal(String::new);
    let mut editing = use_signal(|| None::<(VmIdentityBindings, Option<IdentityBinding>)>);
    let mut removing = use_signal(|| None::<IdentityBinding>);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let pagination = use_pagination(vm_id.clone());
    let rows = use_resource(move || {
        let _ = refresh();
        let id = id();
        async move {
            common::fetch::<VmIdentityBindings>(&format!("/v1/vms/{}/identities", encode(&id)))
                .await
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(15_000).await;
            if !rows.pending() {
                refresh += 1;
            }
        }
    });
    let result = rows.read().clone();
    let add_current = result.as_ref().and_then(|r| r.as_ref().ok()).cloned();
    let can_add = add_current.is_some() && !rows.pending();
    rsx! {
        div { class: "heading compact", h3 { "Credentials" }
            div { class: "actions", button { onclick: move |_|refresh += 1, "Refresh" }
                button { class: "primary", disabled: !can_add, onclick: move |_| { if let Some(current) = &add_current { editing.set(Some((current.clone(), None))); } }, "Grant access" } }
        }
        Notice { message: error() }
        match result {
            Some(Ok(current)) => rsx! {
                if current.bindings.is_empty() { p { "No credential access granted to this VM." } }
                else { CatalogTable { headers: &["Credential", "Routing alias", "Use", "Status"],
                    for binding in pagination.slice(&current.bindings).iter().cloned() {
                        { let open = expanded() == binding.id; let binding_id = binding.id.clone(); let edit = binding.clone(); let edit_current = current.clone(); let remove = binding.clone(); rsx! {
                            CatalogRow { key: "{binding.id}", label: binding.identity_alias.clone(), href: common::link("keys",&binding.input.identity_id), open,
                                toggle_title: "Toggle credential access details", ontoggle: move |_|expanded.set(if open { String::new() } else { binding_id.clone() }),
                                td { "{binding.input.alias}" } td { "{purpose_label(binding.input.purpose)}" if let Some(ssh) = &binding.input.ssh { div { class: "small", if ssh.require_host_bound { "Host-bound required" } else { "Host-bound off" } } } } td { CredentialStatus { status: binding.status } }
                            }
                            if open { tr { class: "mount-detail-row", td { colspan: "5", section { class: "mount-detail",
                                if let Some(message) = &binding.status_detail { Notice { message: message.clone(), autoscroll: false } }
                                dl { class: "key-values",
                                    dt { "Fingerprint" } dd { class: "mono small", "{binding.fingerprint}" }
                                    dt { "Agent socket" } dd { class: "mono small", r#"{binding.agent_socket.as_deref().unwrap_or("Not exposed to guest")}"# }
                                    if let Some(ssh) = &binding.input.ssh {
                                        dt { "Remote usernames" } dd { r#"{ssh.remote_users.join(", ")}"# }
                                        dt { "Server trust" } dd { Link { to: common::link("trust",&ssh.trust_id), "View server trust" } }
                                        dt { "Host-bound SSH" } dd { if ssh.require_host_bound { "Required" } else { "Off: destination not verified" } }
                                    }
                                }
                                div { class: "actions",
                                    button { disabled: busy(), onclick: move |_|editing.set(Some((edit_current.clone(), Some(edit.clone())))), "Edit access" }
                                    button { class: "danger subtle", disabled: busy(), onclick: move |_|removing.set(Some(remove.clone())), "Revoke access" }
                                    if binding.input.purpose != firemage_wire::IdentityPurpose::SshAuth {
                                        Check { binding: binding.clone(), vm_id: vm_id.clone() }
                                    }
                                    Link { class: "button", to: format!("/credentials/activity/{}", binding.input.identity_id), "Activity" }
                                }
                                if let Some(config) = &binding.public_configuration { details { class: "credential-guest-configuration", summary { "Guest configuration" } pre { "{config}" } } }
                            } } } }
                        } }
                    }
                } }
                Pager { pagination, total: current.bindings.len() }
                if let Some((edit_current, selected)) = editing() { Modal { title: "Credential access", onclose: move |_|editing.set(None),
                    super::editor::BindingForm { vm_id: vm_id.clone(), current: edit_current, selected,
                        onclose: move |_|editing.set(None), onchanged: move |_| { editing.set(None); refresh += 1; onchanged.call(()); } }
                } }
                if let Some(binding) = removing() { Confirm { title: "Revoke credential access?", description: "Stop this VM from using the credential. Active operations for this binding are canceled.", label: "Revoke access",
                    onclose: move |_|removing.set(None), onconfirm: move |_| {
                        if busy() { return; } busy.set(true); removing.set(None); error.set(String::new());
                        let body = json!({"revision":current.revision,"bindings":current.bindings.iter().filter(|b|b.id != binding.id).map(|b|b.input.clone()).collect::<Vec<_>>()});
                        let path = format!("/v1/vms/{}/identities",encode(&vm_id));
                        spawn(async move {
                            match request("PUT",&path,Some(body),&auth.csrf()).await {
                                Ok(_) => { refresh += 1; onchanged.call(()); }, Err(message) => error.set(message),
                            }
                            busy.set(false);
                        });
                    }
                } }
            },
            Some(Err(message)) => rsx! { Notice { message } },
            None => rsx! { p { "Loading credential access…" } },
        }
    }
}

#[component]
fn Check(binding: IdentityBinding, vm_id: String) -> Element {
    let auth = use_auth();
    let (label, explanation) = match binding.input.purpose {
        firemage_wire::IdentityPurpose::SshAuth => return rsx! {},
        firemage_wire::IdentityPurpose::GitSigning => (
            "Test signing",
            "Sign and verify a local test message in the Git namespace.",
        ),
        firemage_wire::IdentityPurpose::HttpsClient => (
            "Test TLS handshake",
            "Connect to each configured HTTPS destination without sending an HTTP request.",
        ),
    };
    let mut busy = use_signal(|| false);
    let mut message = use_signal(String::new);
    let mut success = use_signal(|| false);
    let mut check = move || {
        if busy() {
            return;
        }
        busy.set(true);
        message.set(String::new());
        let path = format!(
            "/v1/identities/{}/check",
            encode(&binding.input.identity_id)
        );
        let body = json!({"vm_id":vm_id,"binding_alias":binding.input.alias,"authenticate":true});
        spawn(async move {
            match request("POST", &path, Some(body), &auth.csrf()).await {
                Ok(value) => {
                    success.set(matches!(
                        value["outcome"].as_str(),
                        Some("ready" | "allowed" | "verified" | "authenticated" | "presented")
                    ));
                    message.set(text(&value, "message"));
                }
                Err(error) => {
                    success.set(false);
                    message.set(error);
                }
            }
            busy.set(false);
        });
    };
    rsx! {
        button { disabled: busy(), title: explanation, onclick: move |_| check(), "{label}" }
        Notice { message: message(), success: success() }
    }
}
