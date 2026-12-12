use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Info, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use serde_json::json;

/// Export, pcap and Clear beside the tab heading. Clear is administrator-only (like History's
/// delete) and confirms first; it posts the run scope or the VM's whole history to the clear route.
#[component]
pub fn Actions(
    id: String,
    run: Option<String>,
    export_query: String,
    pcap: bool,
    oncleared: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut confirming = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let encoded = encode(&id);
    let pcap_query = run
        .as_deref()
        .map(|run| format!("?run={}", encode(run)))
        .unwrap_or_default();
    let scope = if run.is_some() {
        "this run's network history and pcap"
    } else {
        "this VM's whole network history and pcap"
    };
    let clear_id = encoded.clone();
    let clear_run = run.clone();
    rsx! {
        div { class: "actions",
            Info { title: "Network monitoring",
                p { "Flows are one 5-tuple per minute, not packets. Host is a guess from SNI, DNS or a plaintext HTTP Host line; the Proxy tab has the exact request with its headers redacted." }
                p { "A proxied flow reached a Firemage proxy or tunnel listener on the gateway; whether each request went further is the Proxy tab's verdict." }
                p { "Export writes the filtered rows as JSON lines. Pcap keeps the first 128 bytes of each frame unless the host allows full capture." }
            }
            a { class: "button", href: "/v1/vms/{encoded}/network/export?{export_query}", download: "network-{id}.jsonl", "Export JSON" }
            if pcap {
                a { class: "button", href: "/v1/vms/{encoded}/network/pcap{pcap_query}", download: "network-{id}.pcap", "Download pcap" }
            }
            if auth.is_admin() {
                button { class: "danger subtle", disabled: busy(), onclick: move |_| confirming.set(true), "Clear" }
            }
        }
        Notice { message: error() }
        if confirming() {
            Confirm { title: "Clear network history?", description: format!("Remove {scope}? A scope still being captured cannot be cleared."), label: "Clear history",
                onclose: move |_| confirming.set(false),
                onconfirm: move |_| {
                    confirming.set(false);
                    busy.set(true);
                    error.set(String::new());
                    let path = format!("/v1/vms/{clear_id}/network/clear");
                    let body = match &clear_run { Some(run) => json!({"run": run}), None => json!({}) };
                    spawn(async move {
                        match request("POST", &path, Some(body), &auth.csrf()).await {
                            Ok(_) => oncleared.call(()),
                            Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                } }
        }
    }
}
