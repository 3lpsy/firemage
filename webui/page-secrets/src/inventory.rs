use crate::providers::{ProviderDrawer, ProviderEditor, ProviderList};
use crate::route::{self, SecretsTab};
use crate::secret::{SecretDrawer, SecretEditor, SecretList};
use dioxus::prelude::*;
use firemage_webui_component_layout::{CatalogHeading, CatalogSearch};
use firemage_webui_provider_api::get;
use firemage_wire::{CredentialProvider, SecretMetadata};

type List<T> = Option<Result<Vec<T>, String>>;

fn loaded<T: Clone>(rows: &List<T>) -> Option<Vec<T>> {
    rows.as_ref().and_then(|rows| rows.as_ref().ok()).cloned()
}

/// Open dialog: the secret whose value is replaced (empty creates one), or the provider edited.
#[derive(Clone)]
enum Editing {
    Secret(String),
    Provider(Option<CredentialProvider>),
}

/// Authorized admin catalogs share references and editors beneath the Credentials tabs.
#[component]
pub fn Inventory(tab: SecretsTab, selected: String, navigation: Element) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    if !auth.is_admin() {
        return rsx! { firemage_webui_component_controls::Notice { message: "Administrator access is required." } };
    }
    rsx! { AuthorizedInventory { tab, selected, navigation } }
}

#[component]
fn AuthorizedInventory(tab: SecretsTab, selected: String, navigation: Element) -> Element {
    let mut secrets = use_resource(|| async {
        let value = get("/v1/secrets").await?;
        serde_json::from_value::<Vec<SecretMetadata>>(value).map_err(|e| e.to_string())
    });
    let mut providers = use_resource(|| async {
        let value = get("/v1/credential-providers").await?;
        serde_json::from_value::<Vec<CredentialProvider>>(value).map_err(|e| e.to_string())
    });
    let search = use_signal(String::new);
    let mut editing = use_signal(|| None::<Editing>);
    let mut refresh = move || {
        secrets.restart();
        providers.restart();
    };
    let secret_rows: List<SecretMetadata> = secrets.read().clone();
    let provider_rows: List<CredentialProvider> = providers.read().clone();
    let (secret_list, provider_list) = (loaded(&secret_rows), loaded(&provider_rows));
    let drawer = (!selected.is_empty()).then(|| match tab {
        SecretsTab::Secrets => rsx! { SecretDrawer { key: "{selected}", name: selected.clone(),
            row: secret_list.iter().flatten().find(|row| row.name == selected).cloned(),
            loading: secret_rows.is_none() || secrets.pending(),
            providers: provider_list.clone(),
            onclose: move |_| route::navigate(SecretsTab::Secrets, None),
            onreplace: move |name: String| editing.set(Some(Editing::Secret(name))),
            onchanged: move |_| refresh(),
        } },
        SecretsTab::Providers => rsx! { ProviderDrawer { key: "{selected}",
            row: provider_list.iter().flatten().find(|row| row.id == selected).cloned(),
            loading: provider_rows.is_none() || providers.pending(),
            secrets: secret_list.as_ref().map(|rows| rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>()),
            onclose: move |_| route::navigate(SecretsTab::Providers, None),
            onedit: move |row: CredentialProvider| editing.set(Some(Editing::Provider(Some(row)))),
            onchanged: move |_| refresh(),
        } },
    });
    let is_secrets = tab == SecretsTab::Secrets;
    rsx! {
        section { class: "catalog-page",
            CatalogHeading { eyebrow: "ACCESS", title: "Credentials", refresh_label: "Refresh credentials",
                onrefresh: move |_| refresh(),
                create_label: if is_secrets { "Create secret" } else { "Create credential provider" },
                oncreate: Some(EventHandler::new(move |_| editing.set(Some(if is_secrets { Editing::Secret(String::new()) } else { Editing::Provider(None) })))),
            }
            {navigation}
            CatalogSearch { id: "secrets-search", label: "Search secrets", value: search,
                placeholder: if is_secrets { "Search secrets" } else { "Search credential providers" } }
            if is_secrets { SecretList { rows: secret_rows, search: search(), selected: selected.clone(), details: drawer.unwrap_or_else(VNode::empty) } }
            else { ProviderList { rows: provider_rows, search: search(), selected: selected.clone(), details: drawer.unwrap_or_else(VNode::empty) } }
            match editing() {
                Some(Editing::Secret(name)) => rsx! { SecretEditor { row: secret_list.as_ref().and_then(|rows| rows.iter().find(|row| row.name == name)).cloned(), providers: provider_list.clone(), name, onclose: move |_| editing.set(None),
                    onsaved: move |name: String| { editing.set(None); refresh(); route::navigate(SecretsTab::Secrets, Some(&name)); } } },
                Some(Editing::Provider(row)) => rsx! { ProviderEditor { row, onclose: move |_| editing.set(None),
                    onsaved: move |id: String| { editing.set(None); refresh(); route::navigate(SecretsTab::Providers, Some(&id)); } } },
                None => rsx! {},
            }
        }
    }
}
