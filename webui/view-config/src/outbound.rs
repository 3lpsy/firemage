use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, OutboundConnectionField, OutboundProxyChoice};
use firemage_webui_provider_api::{get, text};
use firemage_wire::{CatalogUpstreamProxy, OutboundConnection, OutboundRoute};
use serde_json::{Value, json};

#[component]
pub(crate) fn HostOutboundField(
    value: Value,
    original_owner: String,
    onchange: EventHandler<Value>,
    disabled: bool,
    #[props(default = "config-oidc".to_owned())] id: String,
    #[props(default = "Routes server discovery, keys and token exchange. Browser redirects and CLI device login use their own connections.".to_owned())]
    description: String,
) -> Element {
    let proxies = use_resource(move || async {
        serde_json::from_value::<Vec<CatalogUpstreamProxy>>(get("/v1/egress/proxies").await?)
            .map_err(|error| error.to_string())
    });
    let auth = firemage_webui_provider_auth::use_auth();
    let current_user = (auth.session)()["user"].clone();
    let owner = text(&value, "owner");
    let mut selected_owner = use_signal(|| {
        if owner.is_empty() {
            text(&current_user, "id")
        } else {
            owner.clone()
        }
    });
    let connection = if value.is_null() {
        Some(OutboundConnection::direct())
    } else {
        serde_json::from_value::<OutboundConnection>(value["connection"].clone()).ok()
    };
    let rows = proxies
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let effective_owner = if owner.is_empty() {
        selected_owner()
    } else {
        owner.clone()
    };
    let route_owner = effective_owner.clone();
    rsx! {
        div { class: "field",
            label { r#for: "{id}-owner", "Proxy owner" }
            select { id: "{id}-owner", disabled, value: effective_owner.clone(),
                onchange: { let connection = connection.clone(); move |event| {
                    let owner = event.value(); selected_owner.set(owner.clone());
                    if let Some(connection) = &connection
                        && matches!(connection.route, OutboundRoute::Proxy { .. }) {
                        onchange.call(json!({"owner":owner,"connection":connection}));
                    }
                } },
                option { value: "", selected: effective_owner.is_empty(), "Choose owner for a proxy" }
                option { value: text(&current_user,"id"), selected: effective_owner == text(&current_user,"id"), "{text(&current_user, \"username\")}" }
                if !original_owner.is_empty() && original_owner != text(&current_user,"id") { option { value: original_owner.clone(), selected: effective_owner == original_owner, "Keep stored owner ({original_owner})" } }
            }
        }
        if !value.is_null() && connection.is_none() { Notice { message: "Invalid connection. Fix Server TOML or choose a valid connection." } }
        OutboundConnectionField {
            id: id.clone(), value: connection.clone(), owner: effective_owner.clone(),
            proxies: rows.iter().map(OutboundProxyChoice::from).collect::<Vec<_>>(), disabled,
            onchange: move |connection: OutboundConnection| {
                if matches!(connection.route, OutboundRoute::Direct) { onchange.call(json!({"connection":connection})); }
                else { onchange.call(json!({"owner":route_owner,"connection":connection})); }
            },
        }
        if let Some(Err(error)) = proxies.read().as_ref() { Notice { message: error.clone() } }
        p { class: "small muted", "New proxy bindings use your account. Existing bindings keep their stored owner. " "{description}" }
    }
}
