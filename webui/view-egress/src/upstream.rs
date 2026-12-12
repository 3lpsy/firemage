use crate::model::Draft;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, OutboundConnectionField, OutboundProxyChoice};
use firemage_wire::{OutboundConnection, OutboundRoute};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
pub struct Target {
    pub index: usize,
    pub tunnel: bool,
    pub socks: bool,
}
impl Target {
    pub fn dom_id(self) -> String {
        let kind = if self.socks {
            "socks"
        } else if self.tunnel {
            "tunnel"
        } else {
            "rule"
        };
        format!("egress-{kind}-{}-upstream", self.index)
    }
    fn rows(self, draft: &mut Draft) -> &mut Vec<Value> {
        if self.socks {
            &mut draft.socks
        } else if self.tunnel {
            &mut draft.tunnels
        } else {
            &mut draft.rules
        }
    }
}

#[derive(Clone)]
pub struct Controls {
    pub owner: String,
    pub can_create_proxy: bool,
    pub editor: Signal<Option<Target>>,
    pub options: Resource<Result<Value, String>>,
}

pub fn connection(row: &Value) -> Option<OutboundConnection> {
    if row["connection"].is_object() {
        return serde_json::from_value(row["connection"].clone()).ok();
    }
    match row["upstream"]["mode"].as_str() {
        Some("direct") => Some(OutboundConnection::direct()),
        Some("proxy") => Some(OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: crate::model::string(&row["upstream"], "proxy"),
            },
            dns: None,
        }),
        _ => None,
    }
}

pub fn select(draft: Signal<Draft>, target: Target, selected: String) {
    set_connection(
        draft,
        target,
        OutboundConnection {
            route: OutboundRoute::Proxy { proxy: selected },
            dns: None,
        },
    );
}
fn set_connection(mut draft: Signal<Draft>, target: Target, connection: OutboundConnection) {
    if let Some(row) = target
        .rows(&mut draft.write())
        .get_mut(target.index)
        .and_then(Value::as_object_mut)
    {
        row.insert("connection".into(), json!(connection));
        row.remove("upstream");
    }
}

#[component]
pub fn Upstream(
    draft: Signal<Draft>,
    index: usize,
    #[props(default)] tunnel: bool,
    #[props(default)] socks: bool,
) -> Element {
    let mut controls = use_context::<Controls>();
    let target = Target {
        index,
        tunnel,
        socks,
    };
    let row = {
        let draft = draft.read();
        let rows = if socks {
            &draft.socks
        } else if tunnel {
            &draft.tunnels
        } else {
            &draft.rules
        };
        rows.get(index).cloned().unwrap_or_default()
    };
    let options = controls.options.read();
    let proxies = options
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            serde_json::from_value::<firemage_wire::CatalogUpstreamProxy>(row.clone()).ok()
        })
        .map(|row| OutboundProxyChoice::from(&row))
        .collect();
    rsx! {
        OutboundConnectionField {
            id: target.dom_id(), value: connection(&row), proxies, owner: controls.owner.clone(),
            disabled: !options.as_ref().is_some_and(Result::is_ok),
            udp: socks && row["transport"] == "udp",
            allow_proxy_dns: crate::model::string(&row, "allowed_ips").is_empty(),
            onchange: move |connection| set_connection(draft, target, connection),
        }
        div { class: "actions wrap",
            if controls.can_create_proxy {
                button { r#type: "button", onclick: move |_| { controls.editor.set(Some(target)); firemage_webui_component_layout::scroll_to_top(); }, "Create proxy" }
            }
            button { r#type: "button", onclick: move |_| controls.options.restart(), "Refresh proxies" }
        }
        if options.is_none() { p { class: "small muted", role: "status", "Loading proxies…" } }
        if let Some(Err(message)) = options.as_ref() { Notice { message: message.clone() } }
    }
}
