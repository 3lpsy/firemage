use dioxus::prelude::*;
use firemage_webui_component_controls::Status;
use firemage_webui_component_layout::{CatalogTab, CatalogTabs};
use firemage_webui_routes::CredentialsTab;
use firemage_wire::{IdentityPurpose, IdentityStatus};

#[component]
pub fn Tabs(active: CredentialsTab) -> Element {
    let admin = firemage_webui_provider_auth::use_auth().is_admin();
    rsx! { CatalogTabs {
        tabs: CredentialsTab::ALL.into_iter().filter(|tab| tab.is_visible_to(admin)).map(|tab| CatalogTab {
            label: tab.label(), path: tab.slug(), count: None, active: tab == active,
        }).collect(),
        onselect: firemage_webui_routes::navigate_credentials,
    } }
}

pub fn purpose_label(purpose: IdentityPurpose) -> &'static str {
    match purpose {
        IdentityPurpose::SshAuth => "SSH authentication",
        IdentityPurpose::GitSigning => "Git signing",
        IdentityPurpose::HttpsClient => "HTTPS client certificate",
    }
}
pub fn status_label(status: IdentityStatus) -> &'static str {
    match status {
        IdentityStatus::Disabled => "Disabled",
        IdentityStatus::Locked => "Locked",
        IdentityStatus::Ready => "Ready",
        IdentityStatus::Expired => "Expired",
        IdentityStatus::NotYetValid => "Not yet valid",
        IdentityStatus::Invalid => "Invalid",
        IdentityStatus::Unavailable => "Unavailable",
        IdentityStatus::WaitingForCapacity => "Waiting for capacity",
        IdentityStatus::PendingServerTrust => "Pending server trust",
    }
}
#[component]
pub fn CredentialStatus(status: IdentityStatus) -> Element {
    rsx! { Status { value: status_label(status) } }
}

pub fn link(tab: &str, id: &str) -> String {
    format!(
        "#credentials/{tab}/{}",
        firemage_webui_provider_api::encode(id)
    )
}
pub fn toggle(tab: &str, id: &str, open: bool) {
    firemage_webui_routes::navigate_credentials(&if open {
        tab.to_owned()
    } else {
        format!("{tab}/{}", firemage_webui_provider_api::encode(id))
    });
}
pub async fn fetch<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_value(firemage_webui_provider_api::get(path).await?)
        .map_err(|error| error.to_string())
}
