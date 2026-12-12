use super::{
    SourceForm,
    auth_model::HeaderForm,
    secrets::{AuthSecret, SecretChoice, SecretKind},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Info, Notice};
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

#[component]
pub fn AuthFields(mut form: Signal<SourceForm>, disabled: bool) -> Element {
    let mut secrets = use_resource(|| async { get("/v1/secrets").await });
    let names: Vec<String> = secrets
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| text(row, "name"))
        .collect();
    let unavailable = disabled || !secrets.read().as_ref().is_some_and(Result::is_ok);
    rsx! { fieldset { disabled,
        legend { "Authentication" Info { title: "Asset authentication",
            "Credential values come from Secrets. Custom headers can accompany Basic authentication or AWS SigV4. Basic and SigV4 both write Authorization, so choose one of those methods." } }
        if let Some(Err(message)) = secrets.read().as_ref() { Notice { message: message.clone() } }
        label { class: "check", input { id: "asset-auth-basic", r#type: "checkbox", checked: form.read().auth.basic,
            onchange: move |event| { form.write().auth.basic = event.checked(); if event.checked() { form.write().auth.sigv4 = false; } } } "Basic authentication" }
        if form.read().auth.basic {
            AuthSecret { id: "asset-auth-username", label: "Username secret", form, kind: SecretKind::Username, names: names.clone(), disabled: unavailable, onrefresh: move |_| secrets.restart() }
            AuthSecret { id: "asset-auth-password", label: "Password secret", form, kind: SecretKind::Password, names: names.clone(), disabled: unavailable, onrefresh: move |_| secrets.restart() }
        }
        label { class: "check", input { id: "asset-auth-sigv4", r#type: "checkbox", checked: form.read().auth.sigv4,
            onchange: move |event| { form.write().auth.sigv4 = event.checked(); if event.checked() { form.write().auth.basic = false; } } } "AWS SigV4" }
        if form.read().auth.sigv4 {
            div { class: "form-grid",
                label { class: "field", "Region" input { id: "asset-auth-region", value: form.read().auth.region.clone(), required: true, oninput: move |e| form.write().auth.region = e.value() } }
                label { class: "field", "Service" input { id: "asset-auth-service", value: form.read().auth.service.clone(), required: true, oninput: move |e| form.write().auth.service = e.value() } }
            }
            AuthSecret { id: "asset-auth-access-key", label: "Access key ID secret", form, kind: SecretKind::AccessKey, names: names.clone(), disabled: unavailable, onrefresh: move |_| secrets.restart() }
            AuthSecret { id: "asset-auth-secret-key", label: "Secret access key secret", form, kind: SecretKind::SecretKey, names: names.clone(), disabled: unavailable, onrefresh: move |_| secrets.restart() }
            AuthSecret { id: "asset-auth-session-token", label: "Session token secret (optional)", form, kind: SecretKind::SessionToken, names: names.clone(), disabled: unavailable, optional: true, onrefresh: move |_| secrets.restart() }
        }
        if form.read().is_git {
            label { class: "check", input { id: "asset-auth-ssh", r#type: "checkbox", checked: form.read().auth.ssh,
                onchange: move |event| { form.write().auth.ssh = event.checked(); if !event.checked() { form.write().reset_host_key = false; } } } "SSH authentication" }
            if form.read().auth.ssh {
                label { class: "field", "SSH username" input { id: "asset-auth-ssh-user", value: form.read().auth.ssh_username.clone(), required: true, oninput: move |e| form.write().auth.ssh_username = e.value() } }
                AuthSecret { id: "asset-auth-private-key", label: "Private key secret", form, kind: SecretKind::PrivateKey, names: names.clone(), disabled: unavailable, onrefresh: move |_| secrets.restart() }
                AuthSecret { id: "asset-auth-passphrase", label: "Passphrase secret (optional)", form, kind: SecretKind::Passphrase, names: names.clone(), disabled: unavailable, optional: true, onrefresh: move |_| secrets.restart() }
                div { class: "field",
                    div { class: "secret-field-label", label { r#for: "asset-host-key-mode", "SSH host verification" }
                        Info { title: "SSH host verification", "Trust on first use stores the first host key and rejects changes. Explicit verification checks configured known-hosts entries. Ignore accepts any host key and cannot detect an impersonated server." } }
                    select { id: "asset-host-key-mode", value: form.read().auth.host_key_mode.clone(), onchange: move |e| { let mode = e.value(); if mode != "tofu" { form.write().reset_host_key = false; } form.write().auth.host_key_mode = mode; },
                        option { value: "tofu", "Trust on first use" }
                        option { value: "known_hosts", "Explicit known hosts" }
                        option { value: "ignore", "Ignore" }
                    }
                }
                if form.read().auth.host_key_mode == "known_hosts" {
                    label { class: "field", "Known-hosts entries" textarea { id: "asset-known-hosts", value: form.read().auth.known_hosts.clone(), rows: 3, required: true, oninput: move |e| form.write().auth.known_hosts = e.value() } }
                }
            }
        }
        div { class: "heading compact", h3 { "Custom headers" }
            Info { title: "Custom headers", "Enter each header name and select its value from Secrets. A prefix is prepended exactly, including spaces. Use Authorization with the prefix Bearer followed by a space for a bearer token." }
        }
        for index in 0..form.read().auth.headers.len() {
            div { class: "form-grid asset-header-fields", key: "header-{index}",
                label { class: "field", span { "Header name" } input { id: "asset-header-name-{index}", value: form.read().auth.headers[index].name.clone(), required: true, oninput: move |e| form.write().auth.headers[index].name = e.value() } }
                SecretChoice { id: "asset-header-secret-{index}", label: "Value secret", value: form.read().auth.headers[index].secret.clone(), names: names.clone(), disabled: unavailable,
                    onrefresh: move |_| secrets.restart(), onchange: move |value| form.write().auth.headers[index].secret = value }
                label { class: "field", span { "Prefix (optional)" } input { id: "asset-header-prefix-{index}", value: form.read().auth.headers[index].prefix.clone(), oninput: move |e| form.write().auth.headers[index].prefix = e.value() } }
                button { r#type: "button", "aria-label": "Remove header {index + 1}", onclick: move |_| { form.write().auth.headers.remove(index); }, "Remove" }
            }
        }
        div { class: "actions",
            button { r#type: "button", onclick: move |_| form.write().auth.headers.push(HeaderForm::default()), "+ Add header" }
            button { r#type: "button", onclick: move |_| form.write().auth.headers.push(HeaderForm { name: "Authorization".into(), prefix: "Bearer ".into(), secret: String::new() }), "+ Bearer token" }
        }
    } }
}
