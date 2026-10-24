use crate::{Info, Notice, ResourceSelect};
use dioxus::prelude::*;
use firemage_wire::{CatalogUpstreamProxy, DestinationDns, OutboundConnection, OutboundRoute};

#[derive(Clone, Debug, PartialEq)]
pub struct OutboundProxyChoice {
    pub id: String,
    pub owner_id: String,
    pub label: String,
    pub dns: DestinationDns,
    pub udp: bool,
}

impl From<&CatalogUpstreamProxy> for OutboundProxyChoice {
    fn from(row: &CatalogUpstreamProxy) -> Self {
        Self {
            id: row.id.clone(),
            owner_id: row.owner_id.clone(),
            label: row.input.alias.clone(),
            dns: row.input.proxy.dns,
            udp: row.input.proxy.url.starts_with("socks5://") && row.input.proxy.udp.is_some(),
        }
    }
}

/// A controlled route editor. An absent legacy value stays absent until the user chooses a route.
#[component]
pub fn OutboundConnectionField(
    id: String,
    value: Option<OutboundConnection>,
    proxies: Vec<OutboundProxyChoice>,
    owner: String,
    onchange: EventHandler<OutboundConnection>,
    #[props(default)] disabled: bool,
    #[props(default = true)] allow_proxy_dns: bool,
    #[props(default)] udp: bool,
) -> Element {
    let owned: Vec<_> = proxies
        .into_iter()
        .filter(|row| row.owner_id == owner)
        .collect();
    let selected = match value.as_ref().map(|value| &value.route) {
        Some(OutboundRoute::Direct) => "direct".to_owned(),
        Some(OutboundRoute::Proxy { proxy }) => proxy.clone(),
        None => "legacy".to_owned(),
    };
    let is_direct = selected == "direct";
    let selected_proxy = owned.iter().find(|row| row.id == selected);
    let effective = value
        .as_ref()
        .and_then(|value| value.effective_dns(selected_proxy.map(|row| row.dns)).ok());
    let mut options = vec![("direct".to_owned(), "Direct".to_owned())];
    if value.is_none() {
        options.push((
            "legacy".into(),
            "Keep existing route until migration".into(),
        ));
    }
    options.extend(owned.iter().map(|row| (row.id.clone(), row.label.clone())));
    let mut unavailable = vec!["legacy".into()];
    if udp {
        unavailable.extend(
            owned
                .iter()
                .filter(|row| !row.udp)
                .map(|row| row.id.clone()),
        );
    }
    let dns = match value.as_ref().and_then(|value| value.dns) {
        Some(DestinationDns::Server) => "server",
        Some(DestinationDns::Proxy) => "proxy",
        None => "",
    };
    let retained = value.clone();
    let dns_value = value.clone();
    let effective_label = if effective == Some(DestinationDns::Server) {
        "Server"
    } else {
        "Proxy"
    };
    rsx! {
        div { class: "outbound-connection form-grid",
            div { class: "field",
                label { r#for: "{id}-route", "Connection" }
                ResourceSelect {
                    id: format!("{id}-route"), value: selected.clone(), options,
                    placeholder: "Choose connection", disabled,
                    unavailable_disabled: true, disabled_options: unavailable,
                    onchange: move |selected: String| {
                        if selected.is_empty() || selected == "legacy" { return; }
                        onchange.call(if selected == "direct" { OutboundConnection::direct() } else {
                            OutboundConnection { route: OutboundRoute::Proxy { proxy: selected }, dns: retained.as_ref().and_then(|value| value.dns) }
                        });
                    },
                }
                if value.is_some() && !is_direct && selected_proxy.is_none() {
                    Notice { message: "The selected proxy is unavailable to this owner. Choose an available connection before saving." }
                }
                if udp && selected_proxy.is_some_and(|row| !row.udp) {
                    Notice { message: "UDP requires a SOCKS5 proxy with UDP enabled." }
                }
            }
            div { class: "field",
                label { r#for: "{id}-dns", "Destination DNS" }
                if is_direct {
                    input { id: "{id}-dns", value: "Server", disabled: true }
                } else {
                    select { id: "{id}-dns", value: dns, disabled: disabled || value.is_none(),
                        onchange: move |event| {
                            if let Some(mut connection) = dns_value.clone() {
                                connection.dns = match event.value().as_str() {
                                    "server" => Some(DestinationDns::Server),
                                    "proxy" => Some(DestinationDns::Proxy),
                                    _ => None,
                                };
                                onchange.call(connection);
                            }
                        },
                        option { value: "", selected: dns.is_empty(), "Use proxy setting" }
                        option { value: "server", selected: dns == "server", "Server" }
                        option { value: "proxy", selected: dns == "proxy", disabled: !allow_proxy_dns, "Proxy" }
                    }
                }
                div { class: "inline-info",
                    if effective.is_some() {
                        span { class: "small", "Effective DNS: {effective_label}" }
                    }
                    Info { title: "Destination DNS",
                        "Server resolves and checks destination addresses. Proxy delegates the hostname and requires a host-authorized grant. A failed proxy never falls back to Direct."
                    }
                }
            }
        }
    }
}
