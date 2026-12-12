use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{
    CredentialProvider, SecretCheck, SecretCheckStatus, SecretMetadata, SecretSource,
};

pub(super) fn status_label(status: SecretCheckStatus) -> &'static str {
    match status {
        SecretCheckStatus::Configured => "Configured",
        SecretCheckStatus::Available => "Available",
        SecretCheckStatus::Unavailable => "Unavailable",
        SecretCheckStatus::NotChecked => "Not checked",
    }
}

#[component]
pub(super) fn SourceDetails(
    row: SecretMetadata,
    providers: Option<Vec<CredentialProvider>>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut result = use_signal(|| None::<(u64, SecretCheck)>);
    let check = result()
        .filter(|(revision, _)| *revision == row.revision)
        .map(|(_, check)| check)
        .unwrap_or_else(|| row.check.clone());
    let metadata = match &row.source {
        SecretSource::Stored => rsx! { dt { "Source" } dd { "Stored value" } },
        SecretSource::VaultKv(source) => {
            let label = providers
                .as_ref()
                .and_then(|rows| rows.iter().find(|p| p.id == source.provider))
                .map(|p| p.input.name.clone())
                .unwrap_or_else(|| "Missing provider".into());
            rsx! {
                dt { "Source" } dd { "Vault KV" }
                dt { "Provider" } dd { Link { to: crate::route::href(crate::route::SecretsTab::Providers, &source.provider), "{label}" } }
                dt { "Engine" } dd { "{source.engine:?}" }
                dt { "Mount" } dd { "{source.mount}" }
                dt { "Path" } dd { "{source.path}" }
                dt { "Field" } dd { "{source.field}" }
                dt { "Version" } dd { if let Some(version) = source.version { "{version}" } else { "Latest" } }
            }
        }
    };
    rsx! {
        dl { class: "key-values", {metadata}
            dt { "Revision" } dd { "{row.revision}" }
            dt { "Check" } dd { "{status_label(check.status)}" }
            if let Some(at) = check.checked_at { dt { "Checked" } dd { "{firemage_webui_provider_api::timestamp(&at.into())}" } }
        }
        if let Some(reason) = check.reason { Notice { message: reason } }
        Notice { message: error() }
        if matches!(row.source, SecretSource::VaultKv(_)) {
            div { class: "actions",
                for (operation, label) in [("check", "Check"), ("refresh", "Refresh")] {
                    {
                        let name = row.name.clone();
                        rsx! { button { r#type: "button", disabled: busy(), onclick: move |_| {
                            if busy() { return; }
                            busy.set(true); error.set(String::new());
                            let path = format!("/v1/secrets/{}/{operation}", encode(&name));
                            spawn(async move {
                                match request("POST", &path, None, &auth.csrf()).await {
                                    Ok(value) => {
                                        if operation == "check" {
                                            match serde_json::from_value(value) { Ok(check) => result.set(Some((row.revision, check))), Err(message) => error.set(message.to_string()) }
                                        } else { result.set(None); }
                                        onchanged.call(());
                                    }
                                    Err(message) => error.set(message),
                                }
                                busy.set(false);
                            });
                        }, "{label}" } }
                    }
                }
            }
        }
    }
}
