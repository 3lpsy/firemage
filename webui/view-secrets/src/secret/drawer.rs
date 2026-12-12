use crate::references::{providers_using, source_label};
use crate::route::{self, SecretsTab};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Notice};
use firemage_webui_component_layout::{CatalogDelete, CatalogDrawer};
use firemage_webui_provider_api::{encode, request, timestamp};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{CredentialProvider, SecretMetadata};

/// Inspector for the selected secret. `providers` lists the credential providers that refer to
/// it once that list loads; VM and egress references are not shown.
#[component]
pub fn SecretDrawer(
    name: String,
    row: Option<SecretMetadata>,
    loading: bool,
    providers: Option<Vec<CredentialProvider>>,
    onclose: EventHandler<()>,
    onreplace: EventHandler<String>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut deleting = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let content = match row {
        Some(row) => {
            let using = providers
                .as_deref()
                .map(|providers| providers_using(&row.name, providers));
            let replace = row.name.clone();
            rsx! {
                Notice { message: error() }
                div { class: "actions", button { class: "primary", onclick: move |_| onreplace.call(replace.clone()), "Edit secret" } }
                dl { class: "key-values",
                    dt { "Name" } dd { "{row.name}" }
                    dt { "Updated" } dd { "{timestamp(&row.updated_at.into())}" }
                }
                super::status::SourceDetails { row: row.clone(), providers: providers.clone(), onchanged }
                if let Some(using) = using {
                    h3 { "Credential providers ({using.len()})" }
                    for provider in using.iter() {
                        div { class: "catalog-reference-row", key: "{provider.id}",
                            Link { to: route::href(SecretsTab::Providers, &provider.id), "{provider.input.name}" }
                            span { class: "small muted", "{source_label(&provider.input.source)}" }
                        }
                    }
                    if using.is_empty() { p { class: "small muted", "None" } }
                }
                CatalogDelete { label: "Delete secret", disabled: busy(), ondelete: move |_| deleting.set(true) }
            }
        }
        None if loading => rsx! { p { class: "muted", "Loading details…" } },
        None => rsx! { Notice { message: "Secret not found." } },
    };
    rsx! {
        CatalogDrawer { inline: true, title: name.clone(), label: "Secret details", close_label: "Close secret details", onclose,
            {content}
        }
        if deleting() {
            Confirm { title: "Delete secret?", label: "Delete secret",
                description: format!("Remove {name}? VM operations that require this credential will fail until it is replaced or its references are removed."),
                onclose: move |_| deleting.set(false),
                onconfirm: move |_| {
                    if busy() { return; }
                    busy.set(true); deleting.set(false); error.set(String::new());
                    let path = format!("/v1/secrets/{}", encode(&name));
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
