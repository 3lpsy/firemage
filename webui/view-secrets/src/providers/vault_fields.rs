use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::get;
use firemage_wire::{CatalogUpstreamProxy, OutboundConnection};

#[component]
pub(super) fn VaultFields(
    address: Signal<String>,
    token: Signal<String>,
    namespace: Signal<String>,
    ca: Signal<String>,
    ttl: Signal<String>,
    mut connection: Signal<OutboundConnection>,
    names: Vec<String>,
    owner: String,
    disabled: bool,
    loaded: bool,
) -> Element {
    let proxies = use_resource(|| async {
        serde_json::from_value::<Vec<CatalogUpstreamProxy>>(get("/v1/egress/proxies").await?)
            .map_err(|error| error.to_string())
    });
    let choices = proxies
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .map(|rows| rows.iter().map(OutboundProxyChoice::from).collect())
        .unwrap_or_default();
    rsx! {
        Field { label: "Vault address", id: "provider-vault-address", value: address, kind: "url", required: true, disabled, placeholder: "https://vault.example" }
        super::editor::SecretReference { label: "Bootstrap token Secret", id: "provider-vault-token", value: token, names: names.clone(), required: true, disabled: disabled || !loaded }
        Field { label: "Namespace (optional)", id: "provider-vault-namespace", value: namespace, disabled }
        super::editor::SecretReference { label: "Destination CA Secret", id: "provider-vault-ca", value: ca, names, required: false, disabled: disabled || !loaded }
        Field { label: "Cache lifetime (seconds, 0 disables caching)", id: "provider-vault-ttl", value: ttl, kind: "number", disabled, required: true }
        if let Some(Err(error)) = proxies.read().as_ref() { Notice { message: error.clone() } }
        OutboundConnectionField { id: "provider-vault", value: Some(connection()), proxies: choices, owner, disabled: disabled || !proxies.read().as_ref().is_some_and(Result::is_ok), onchange: move |value| connection.set(value) }
        p { class: "small muted", "Saving checks references without reading Vault. Use Check or Refresh on a Secret to verify access." }
    }
}
