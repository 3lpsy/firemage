use super::*;
use dioxus::prelude::*;
use firemage_webui_routes::{CredentialsPath, CredentialsTab};

#[component]
pub fn Credentials() -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let path = firemage_webui_routes::use_credentials_path();
    let route = CredentialsPath::parse(&path());
    use_effect(move || {
        firemage_webui_routes::ensure_canonical_credentials(&CredentialsPath::parse(&path()));
    });
    let tab = route.tab;
    if !tab.is_visible_to(auth.is_admin()) {
        return rsx! { h1 { "Credentials" } common::Tabs { active: tab }
            firemage_webui_component_controls::Notice { message: "Administrator access is required for this tab." }
        };
    }
    rsx! { div { class: "credentials-page",
        match tab {
            CredentialsTab::Keys => rsx! { keys::Keys { selected: route.selected } },
            CredentialsTab::Trust => rsx! { trust::Trust { selected: route.selected } },
            CredentialsTab::Activity => rsx! { activity::Activity { key: "{route.selected}", selected: route.selected } },
            CredentialsTab::Providers | CredentialsTab::Secrets => rsx! {
                firemage_webui_view_secrets::Inventory {
                    key: "{tab.slug()}",
                    tab: if tab == CredentialsTab::Providers { firemage_webui_view_secrets::SecretsTab::Providers } else { firemage_webui_view_secrets::SecretsTab::Secrets },
                    selected: route.selected, navigation: rsx! { common::Tabs { active: tab } },
                }
            },
        }
    } }
}
