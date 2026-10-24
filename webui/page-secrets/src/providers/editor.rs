use super::form::ProviderForm;
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Field, Modal, Notice};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{
    CredentialProvider, CredentialProviderUpdate, OutboundConnection, ProviderSource, VaultProvider,
};

/// Creates a provider, or edits `row` at its revision; `onsaved` receives the provider ID.
#[component]
pub fn ProviderEditor(
    row: Option<CredentialProvider>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<String>,
) -> Element {
    let auth = use_auth();
    let initial = row
        .as_ref()
        .map(ProviderForm::from_provider)
        .unwrap_or_default();
    let stored = row.as_ref().map(|row| row.input.name.clone());
    let name = use_signal(|| initial.name);
    let mut metadata = use_signal(|| initial.metadata);
    let access = use_signal(|| initial.access);
    let secret = use_signal(|| initial.secret);
    let token = use_signal(|| initial.token);
    let profile = use_signal(|| initial.profile);
    let vault = row.as_ref().and_then(|row| match &row.input.source {
        ProviderSource::VaultKv(vault) => Some(vault.clone()),
        _ => None,
    });
    let mut vault_mode = use_signal(|| vault.is_some());
    let address = use_signal(|| {
        vault
            .as_ref()
            .map(|v| v.address.clone())
            .unwrap_or_default()
    });
    let vault_token = use_signal(|| {
        vault
            .as_ref()
            .map(|v| v.token_secret.clone())
            .unwrap_or_default()
    });
    let namespace = use_signal(|| {
        vault
            .as_ref()
            .and_then(|v| v.namespace.clone())
            .unwrap_or_default()
    });
    let ca = use_signal(|| {
        vault
            .as_ref()
            .and_then(|v| v.ca_secret.clone())
            .unwrap_or_default()
    });
    let ttl = use_signal(|| {
        vault
            .as_ref()
            .map_or(60, |v| v.cache_ttl_seconds)
            .to_string()
    });
    let connection = use_signal(|| {
        vault
            .as_ref()
            .map(|v| v.connection.clone())
            .unwrap_or_else(OutboundConnection::direct)
    });
    let owner = row
        .as_ref()
        .map(|row| row.owner_id.clone())
        .unwrap_or_else(|| {
            (auth.session)()["user"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        });
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let secrets = use_resource(|| async { get("/v1/secrets").await });
    let names: Vec<String> = secrets
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
        .map(|row| text(row, "name"))
        .collect();
    rsx! {
        Modal { title: if row.is_some() { "Edit credential provider" } else { "Create credential provider" }, onclose,
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() { return; }
                let preserved_source = if vault_mode() {
                    let cache_ttl_seconds = match ttl().parse::<u16>() { Ok(value) if value <= 300 => value, _ => { error.set("Cache lifetime must be 0-300 seconds.".into()); return; } };
                    Some(ProviderSource::VaultKv(VaultProvider { address: address().trim().into(), token_secret: vault_token(), namespace: (!namespace().is_empty()).then(&*namespace), ca_secret: (!ca().is_empty()).then(&*ca), connection: connection(), cache_ttl_seconds }))
                } else { None };
                let form = ProviderForm { name: name(), metadata: metadata(), access: access(), secret: secret(), token: token(), profile: profile(), preserved_source };
                let previous = row.as_ref().map(|row| row.input.name.as_str());
                let input = match form.input(previous) { Ok(input) => input, Err(message) => { error.set(message); return; } };
                let (method, path, body) = if let Some(row) = &row {
                    ("PUT", format!("/v1/credential-providers/{}", encode(&row.id)), serde_json::to_value(CredentialProviderUpdate { revision: row.revision, input }))
                } else { ("POST", "/v1/credential-providers".into(), serde_json::to_value(input)) };
                let body = match body { Ok(body) => body, Err(message) => { error.set(message.to_string()); return; } };
                busy.set(true); error.set(String::new());
                let id = row.as_ref().map(|row| row.id.clone());
                spawn(async move {
                    match request(method, &path, Some(body), &auth.csrf()).await {
                        Ok(value) => onsaved.call(id.unwrap_or_else(|| text(&value, "id"))), Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                Field { label: "Name", id: "provider-name", value: name, required: true }
                AliasHint { kind: "credential provider name", value: name().trim().to_owned(), previous: stored }
                label { class: "field", r#for: "provider-source", span { "Credential source" }
                    select { id: "provider-source", value: if vault_mode() { "vault" } else if metadata() { "metadata" } else { "stored" }, onchange: move |event| { vault_mode.set(event.value() == "vault"); metadata.set(event.value() == "metadata"); },
                        option { value: "vault", selected: vault_mode(), "Vault KV" }
                        option { value: "stored", selected: !metadata() && !vault_mode(), "AWS named secrets" }
                        option { value: "metadata", selected: metadata(), "EC2 instance profile" }
                    }
                }
                if let Some(Err(message)) = secrets.read().as_ref() { Notice { message: message.clone() } }
                if secrets.read().is_none() { p { role: "status", "Loading secrets…" } }
                if vault_mode() {
                    super::vault_fields::VaultFields { address, token: vault_token, namespace, ca, ttl, connection, names: names.clone(), owner, disabled: busy(), loaded: secrets.read().as_ref().is_some_and(Result::is_ok) }
                } else if metadata() {
                    Field { label: "Authorized host profile", id: "provider-profile", value: profile, required: true }
                    p { class: "small muted", "The host configuration must authorize this profile for your account. The server uses IMDSv2 and refreshes temporary credentials automatically." }
                } else {
                    SecretReference { label: "Access key secret", id: "provider-access", value: access, names: names.clone(), required: true, disabled: busy() || !secrets.read().as_ref().is_some_and(Result::is_ok) }
                    SecretReference { label: "Secret key secret", id: "provider-secret", value: secret, names: names.clone(), required: true, disabled: busy() || !secrets.read().as_ref().is_some_and(Result::is_ok) }
                    SecretReference { label: "Session token secret", id: "provider-token", value: token, names, required: false, disabled: busy() || !secrets.read().as_ref().is_some_and(Result::is_ok) }
                    p { class: "small muted", "Create the named secrets first. Leave the session token empty for long-lived access keys." }
                }
                p { class: "small muted", "Provider connections fetch credentials. Resource connections carry application requests. EC2 metadata routing is set in the authorized host profile." }
                div { class: "actions end",
                    button { r#type: "button", onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy(), "Save provider" }
                }
            }
        }
    }
}

#[component]
pub(super) fn SecretReference(
    label: String,
    id: String,
    mut value: Signal<String>,
    names: Vec<String>,
    required: bool,
    disabled: bool,
) -> Element {
    rsx! {
        div { class: "field", label { r#for: id.clone(), "{label}" }
            firemage_webui_component_controls::ResourceSelect { id: id.clone(), value: value(), required, disabled,
                placeholder: if required { "Select a secret" } else { "None" },
                options: names.into_iter().map(|name| (name.clone(), name)).collect(),
                onchange: move |name| value.set(name),
            }
        }
    }
}
