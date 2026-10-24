use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{
    CredentialProvider, ProviderSource, SecretMetadata, SecretSource, VaultKvEngine, VaultKvSource,
};
use serde_json::json;

/// Edits source metadata without fetching a value. Stored replacements remain write-only.
#[component]
pub fn SecretEditor(
    name: String,
    row: Option<SecretMetadata>,
    providers: Option<Vec<CredentialProvider>>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<String>,
) -> Element {
    let auth = use_auth();
    let replacing = !name.is_empty();
    let stored = replacing.then(|| name.clone());
    let original = use_signal(|| row);
    let revision = original.read().as_ref().map(|row| row.revision);
    let remote = original.read().as_ref().and_then(|row| match &row.source {
        SecretSource::VaultKv(source) => Some(source.clone()),
        _ => None,
    });
    let mut source = use_signal(|| if remote.is_some() { "vault" } else { "stored" }.to_owned());
    let name = use_signal(|| name);
    let mut value = use_signal(String::new);
    let mut multiline = use_signal(|| false);
    let mut provider = use_signal(|| {
        remote
            .as_ref()
            .map(|s| s.provider.clone())
            .unwrap_or_default()
    });
    let mut engine = use_signal(|| {
        remote
            .as_ref()
            .map(|s| s.engine)
            .unwrap_or(VaultKvEngine::V2)
    });
    let mount = use_signal(|| remote.as_ref().map(|s| s.mount.clone()).unwrap_or_default());
    let path = use_signal(|| remote.as_ref().map(|s| s.path.clone()).unwrap_or_default());
    let field = use_signal(|| remote.as_ref().map(|s| s.field.clone()).unwrap_or_default());
    let version = use_signal(|| {
        remote
            .as_ref()
            .and_then(|s| s.version)
            .map(|v| v.to_string())
            .unwrap_or_default()
    });
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let choices: Vec<_> = providers
        .unwrap_or_default()
        .into_iter()
        .filter(|p| matches!(p.input.source, ProviderSource::VaultKv(_)))
        .collect();
    rsx! {
        Modal { title: if replacing { "Edit secret" } else { "Create secret" }, onclose: move |_| { if !busy() { onclose.call(()); } },
            form { onsubmit: move |event| {
                event.prevent_default();
                if busy() { return; }
                if replacing && revision.is_none() { error.set("Reload the Secret before editing.".into()); return; }
                if let Err(message) = firemage_wire::ensure_alias_change("secret name", &name(), stored.as_deref()) {
                    error.set(message.to_string()); return;
                }
                let (suffix, body) = if source() == "vault" {
                    let version = if engine() == VaultKvEngine::V1 || version().trim().is_empty() { None } else {
                        match version().trim().parse::<u64>() { Ok(value) if value > 0 => Some(value), _ => { error.set("Version must be a positive integer.".into()); return; } }
                    };
                    let source = VaultKvSource { provider: provider(), engine: engine(), mount: mount().trim().into(), path: path().trim().into(), field: field(), version };
                    if let Err(message) = source.ensure_valid() { error.set(message); return; }
                    ("/source", json!({"revision":revision, "source":source}))
                } else {
                    if let Err(message) = firemage_wire::ensure_secret_value(&value()) { error.set(message.to_string()); return; }
                    ("", json!({"value":value(), "revision":revision}))
                };
                busy.set(true); error.set(String::new());
                let path = format!("/v1/secrets/{}{suffix}", encode(&name()));
                let saved = name();
                spawn(async move {
                    match request("PUT", &path, Some(body), &auth.csrf()).await {
                        Ok(_) => { value.set(String::new()); onsaved.call(saved); },
                        Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                Notice { message: error() }
                Field { label: "Secret name", id: "secret-name", value: name, required: true, disabled: replacing || busy(), placeholder: "openai-key" }
                if !replacing { AliasHint { kind: "secret name", value: name() } }
                label { class: "field", r#for: "secret-source", "Source"
                    select { id: "secret-source", value: source(), disabled: busy(), onchange: move |event| source.set(event.value()),
                        option { value: "stored", selected: source() == "stored", "Stored value" }
                        option { value: "vault", selected: source() == "vault", "Vault KV" }
                    }
                }
                if source() == "vault" {
                    label { class: "field", r#for: "secret-provider", "Vault provider"
                        select { id: "secret-provider", value: provider(), required: true, disabled: busy(), onchange: move |event| provider.set(event.value()),
                            option { value: "", selected: provider().is_empty(), disabled: true, "Choose a provider" }
                            if !provider().is_empty() && !choices.iter().any(|p| p.id == provider()) { option { value: provider(), selected: true, disabled: true, "Missing provider" } }
                            for row in choices { option { value: row.id.clone(), selected: provider() == row.id, "{row.input.name}" } }
                        }
                    }
                    label { class: "field", r#for: "secret-engine", "KV engine"
                        select { id: "secret-engine", value: if engine() == VaultKvEngine::V1 { "v1" } else { "v2" }, disabled: busy(), onchange: move |event| engine.set(if event.value() == "v1" { VaultKvEngine::V1 } else { VaultKvEngine::V2 }),
                            option { value: "v1", selected: engine() == VaultKvEngine::V1, "KV v1" } option { value: "v2", selected: engine() == VaultKvEngine::V2, "KV v2" }
                        }
                    }
                    Field { label: "Mount", id: "secret-mount", value: mount, required: true, disabled: busy(), placeholder: "secret" }
                    Field { label: "Path", id: "secret-path", value: path, required: true, disabled: busy(), placeholder: "application/production" }
                    Field { label: "String field", id: "secret-field", value: field, required: true, disabled: busy(), placeholder: "token" }
                    if engine() == VaultKvEngine::V2 { Field { label: "Version (empty uses latest)", id: "secret-version", value: version, kind: "number", disabled: busy() } }
                    p { class: "small muted", "Saving checks references without reading Vault. Check access after saving." }
                } else {
                    label { class: "check", input { id: "secret-multiline", r#type: "checkbox", checked: multiline(), disabled: busy(), onchange: move |event| multiline.set(event.checked()) } "Multiline value" }
                    if multiline() {
                        label { class: "field", r#for: "secret-value", "Secret value"
                            textarea { id: "secret-value", value: value(), required: true, disabled: busy(), spellcheck: "false", autocomplete: "off", oninput: move |event| value.set(event.value()) }
                        }
                    } else { Field { label: "Secret value", id: "secret-value", value, kind: "password", required: true, disabled: busy() } }
                    p { class: "small muted", "The value is never returned by the API or shown after saving." }
                }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy(), "Save secret" }
                }
            }
        }
    }
}
