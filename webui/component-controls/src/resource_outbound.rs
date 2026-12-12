use crate::{Notice, OutboundConnectionField, OutboundProxyChoice};
use dioxus::prelude::*;
use firemage_webui_provider_api::get;
use firemage_wire::{CatalogUpstreamProxy, OutboundConnection, ResourceSourceView};

/// Resource forms fetch one owner-filtered proxy catalog and preserve an omitted legacy route.
#[component]
pub fn ResourceConnectionField(
    id: String,
    owner: String,
    value: Option<OutboundConnection>,
    onchange: EventHandler<OutboundConnection>,
    #[props(default)] disabled: bool,
) -> Element {
    let mut catalog = use_resource(|| async {
        serde_json::from_value::<Vec<CatalogUpstreamProxy>>(get("/v1/egress/proxies").await?)
            .map_err(|error| error.to_string())
    });
    let proxies = catalog
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|rows| rows.iter().map(OutboundProxyChoice::from).collect())
        .unwrap_or_default();
    rsx! {
        OutboundConnectionField { id, owner, value, onchange, proxies, disabled: disabled || !catalog.read().as_ref().is_some_and(Result::is_ok) }
        if let Some(Err(message)) = catalog.read().as_ref() {
            Notice { message: message.clone() }
            button { r#type: "button", disabled, onclick: move |_| catalog.restart(), "Retry proxies" }
        }
    }
}

/// Catalog attachments use their retained source route; they cannot override it per VM.
#[component]
pub fn ResourceSourceDetails(path: String, href: String) -> Element {
    let source = use_resource(use_reactive((&path,), |(path,)| async move {
        serde_json::from_value::<Option<ResourceSourceView>>(get(&path).await?)
            .map_err(|error| error.to_string())
    }));
    rsx! {
        match source.read().as_ref() {
            Some(Ok(Some(value))) => rsx! {
                p { class: "small", "Source connection: "
                    match &value.connection.route {
                        firemage_wire::OutboundRoute::Direct => rsx! { "Direct" },
                        firemage_wire::OutboundRoute::Proxy { proxy } => rsx! { Link { to: format!("/egress/proxies/{proxy}"), "Named proxy" } },
                    }
                    " · DNS: " if value.effective_dns == firemage_wire::DestinationDns::Server { "Server" } else { "Proxy" }
                    " · " Link { to: href, "Catalog source" }
                }
            },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            _ => rsx! {},
        }
    }
}

#[component]
pub fn ConnectionDetails(value: Option<OutboundConnection>) -> Element {
    let proxies = use_resource(|| async {
        serde_json::from_value::<Vec<CatalogUpstreamProxy>>(get("/v1/egress/proxies").await?)
            .map_err(|error| error.to_string())
    });
    let Some(value) = value else {
        return rsx! { p { class: "small muted", "Connection pending migration" } };
    };
    let selected = match &value.route {
        firemage_wire::OutboundRoute::Direct => None,
        firemage_wire::OutboundRoute::Proxy { proxy } => proxies
            .read()
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|rows| rows.iter().find(|row| row.id == *proxy))
            .cloned(),
    };
    let dns = value
        .effective_dns(selected.as_ref().map(|row| row.input.proxy.dns))
        .ok();
    let label = match dns {
        Some(firemage_wire::DestinationDns::Server) => "Server",
        Some(firemage_wire::DestinationDns::Proxy) => "Proxy",
        None => "Unavailable",
    };
    rsx! { p { class: "small", "Connection: "
        match value.route {
            firemage_wire::OutboundRoute::Direct=>rsx! {"Direct"},
            firemage_wire::OutboundRoute::Proxy { proxy }=>rsx! { Link { to: format!("/egress/proxies/{proxy}"), "{selected.as_ref().map(|row|row.input.alias.as_str()).unwrap_or(\"Unavailable proxy\")}" } },
        }
        " · DNS: {label}"
    } }
}
