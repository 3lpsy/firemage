use dioxus::prelude::*;
use firemage_webui_component_controls::{IconButton, Notice, SectionHeading};
use firemage_webui_provider_api::{get, text};
use firemage_webui_routes::EgressTab;
use serde_json::Value;

#[component]
pub fn Egress(vm: Value, tab: EgressTab, onchanged: EventHandler<()>) -> Element {
    let id = text(&vm, "id");
    let mut refresh = use_signal(|| 0u32);
    let status_id = id.clone();
    let status = use_resource(move || {
        let id = status_id.clone();
        let _ = refresh();
        async move { get(&format!("/v1/vms/{id}/egress")).await }
    });
    let network = text(&vm["spec"]["network"], "network");
    let networks = use_resource(|| async { get("/v1/networks").await });
    let inferred = networks
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|v| v.as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|r| text(r, "id") == network)
                .or_else(|| rows.iter().find(|r| text(r, "name") == network))
        })
        .is_some_and(|r| r["policy"]["mode"] == "firemage-only");
    let restricted = status
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|v| v["restricted_network"].as_bool())
        .unwrap_or(inferred);
    rsx! {
        if tab == EgressTab::Policy {
            crate::vm_edit::Edit { vm: vm.clone(), restricted, onchanged: move |_| { refresh += 1; onchanged.call(()); } }
        } else {
            SectionHeading { title: match tab { EgressTab::Proxy => "HTTP proxy", EgressTab::Rules => "Rules", EgressTab::Socks => "SOCKS5", EgressTab::Tunnels => "Tunnels", EgressTab::Policy => "Policy" },
                IconButton { icon: "refresh", label: "Refresh egress", onclick: move |_| refresh += 1 }
            }
        }
        match status.read().as_ref() {
            Some(Ok(value)) => rsx! { crate::summary::Summary { value: value.clone(), tab } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            None => rsx! { p { "Loading egress…" } },
        }
    }
}
