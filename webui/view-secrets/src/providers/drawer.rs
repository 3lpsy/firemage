use crate::references::source_label;
use crate::route::{self, SecretsTab};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Notice};
use firemage_webui_component_layout::{CatalogDelete, CatalogDrawer};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{CredentialProvider, ProviderSource};

/// Inspector for the selected provider. `secrets` holds the owner's secret names once loaded, so
/// references to deleted secrets show as missing.
#[component]
pub fn ProviderDrawer(
    row: Option<CredentialProvider>,
    loading: bool,
    secrets: Option<Vec<String>>,
    onclose: EventHandler<()>,
    onedit: EventHandler<CredentialProvider>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut deleting = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let title = row.as_ref().map_or_else(
        || "Credential provider".into(),
        |row| row.input.name.clone(),
    );
    let content = match row.clone() {
        Some(row) => {
            let edit = row.clone();
            rsx! {
                Notice { message: error() }
                div { class: "actions", button { class: "primary", onclick: move |_| onedit.call(edit.clone()), "Edit provider" } }
                dl { class: "key-values",
                    dt { "Name" } dd { "{row.input.name}" }
                    dt { "Source" } dd { "{source_label(&row.input.source)}" }
                    match &row.input.source {
                        ProviderSource::VaultKv(vault) => rsx! {
                            dt { "Address" } dd { "{vault.address}" }
                            dt { "Token Secret" } dd { SecretLink { name: vault.token_secret.clone(), secrets: secrets.clone() } }
                            dt { "Namespace" } dd { {vault.namespace.as_deref().unwrap_or("None")} }
                            dt { "CA Secret" } dd { if let Some(name) = &vault.ca_secret { SecretLink { name: name.clone(), secrets: secrets.clone() } } else { "System trust" } }
                            dt { "Cache lifetime" } dd { "{vault.cache_ttl_seconds} seconds" }
                            dt { "Connection" } dd { firemage_webui_component_controls::ConnectionDetails { value: Some(vault.connection.clone()) } }
                        },
                        ProviderSource::StoredAws { access_key_secret, secret_key_secret, session_token_secret } => rsx! {
                            dt { "Access key secret" } dd { SecretLink { name: access_key_secret.clone(), secrets: secrets.clone() } }
                            dt { "Secret key secret" } dd { SecretLink { name: secret_key_secret.clone(), secrets: secrets.clone() } }
                            dt { "Session token secret" }
                            dd { if let Some(name) = session_token_secret { SecretLink { name: name.clone(), secrets: secrets.clone() } } else { "None" } }
                        },
                        ProviderSource::Ec2ImdsV2 { profile } => rsx! { dt { "Profile" } dd { "{profile}" } },
                    }
                    dt { "Revision" } dd { "{row.revision}" }
                }
                CatalogDelete { label: "Delete provider", disabled: busy(), note: "Providers referenced by Secrets, mounts or policies cannot be deleted.",
                    ondelete: move |_| deleting.set(true) }
            }
        }
        None if loading => rsx! { p { class: "muted", "Loading details…" } },
        None => rsx! { Notice { message: "Credential provider not found." } },
    };
    rsx! {
        CatalogDrawer { inline: true, title, label: "Credential provider details", close_label: "Close credential provider details", onclose,
            {content}
        }
        if let (true, Some(row)) = (deleting(), row) {
            Confirm { title: "Delete credential provider?", label: "Delete provider",
                description: format!("Remove {}? Providers referenced by Secrets, mounts or policies cannot be deleted.", row.input.name),
                onclose: move |_| deleting.set(false),
                onconfirm: move |_| {
                    if busy() { return; }
                    busy.set(true); deleting.set(false); error.set(String::new());
                    let path = format!("/v1/credential-providers/{}", encode(&row.id));
                    // Refetch on failure too, so an item deleted elsewhere leaves the list.
                    spawn(async move {
                        match request("DELETE", &path, None, &auth.csrf()).await {
                            Ok(_) => { onchanged.call(()); onclose.call(()); },
                            Err(message) => { error.set(message); onchanged.call(()); },
                        }
                        busy.set(false);
                    });
                }
            }
        }
    }
}

/// Links a referenced secret, or marks it missing when the loaded list lacks it.
#[component]
fn SecretLink(name: String, secrets: Option<Vec<String>>) -> Element {
    if secrets.is_some_and(|names| !names.contains(&name)) {
        return rsx! { "{name} (missing)" };
    }
    rsx! { Link { to: route::href(SecretsTab::Secrets, &name), "{name}" } }
}
