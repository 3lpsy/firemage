use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get};

pub fn use_credential_usage(id: String) -> Resource<Result<Vec<String>, String>> {
    use_resource(move || {
        let path = format!("/v1/assets/{}/credential-usage", encode(&id));
        async move {
            serde_json::from_value(get(&path).await?)
                .map_err(|_| "Could not read credential references.".into())
        }
    })
}

// Subscribe to completion; Resource::pending only peeks and can leave controls disabled.
pub fn is_unreferenced(usage: Resource<Result<Vec<String>, String>>) -> bool {
    matches!(*usage.state().read(), UseResourceState::Ready)
        && matches!(usage.read().as_ref(), Some(Ok(rows)) if rows.is_empty())
}

#[component]
pub fn CredentialUsage(usage: Resource<Result<Vec<String>, String>>) -> Element {
    match usage.read().as_ref() {
        Some(Ok(rows)) if !rows.is_empty() => rsx! {
            div { class: "notice", role: "status",
                p { "This public asset is pinned by credentials or server trust. Import a new certificate or rotate trust through Credentials to replace it." }
                ul { for row in rows { li { "{row}" } } }
                Link { to: "/credentials", "Open Credentials" }
            }
        },
        Some(Err(message)) => rsx! { Notice { message: message.clone() } },
        None => rsx! { p { role: "status", "Checking credential references…" } },
        _ => rsx! {},
    }
}
