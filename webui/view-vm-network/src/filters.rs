use crate::query::{Filters, datetime_ms};
use dioxus::prelude::*;

/// Verdict, text, port and time window inputs; every change resets paging in the parent.
/// `tools` (a Job's run picker) sits at the right end of the row.
#[component]
pub fn FilterRow(
    filters: Signal<Filters>,
    http: bool,
    #[props(default)] tools: Option<Element>,
    onchange: EventHandler<()>,
) -> Element {
    let mut since = use_signal(String::new);
    let mut until = use_signal(String::new);
    let current = filters();
    rsx! {
        div { class: "net-tools",
            if http {
                select { id: "network-protocol", "aria-label": "HTTP protocol", value: "{current.protocol}",
                    onchange: move |event| { filters.write().protocol = event.value(); onchange.call(()); },
                    option { value: "", selected: current.protocol.is_empty(), "All protocols" }
                    option { value: "http", selected: current.protocol == "http", "HTTP" }
                    option { value: "websocket", selected: current.protocol == "websocket", "WebSocket" }
                }
            }
            select { id: "network-verdict", "aria-label": "Verdict", value: "{current.verdict}",
                onchange: move |event| { filters.write().verdict = event.value(); onchange.call(()); },
                option { value: "", selected: current.verdict.is_empty(), "All verdicts" }
                option { value: "allowed", selected: current.verdict == "allowed", "Allowed" }
                option { value: "proxied", selected: current.verdict == "proxied", "Proxied" }
                option { value: "denied", selected: current.verdict == "denied", "Denied" }
                option { value: "failed", selected: current.verdict == "failed", "Failed" }
            }
            input { id: "network-q", class: "text", r#type: "search", placeholder: "host, address, path", "aria-label": "Filter text",
                value: "{current.q}", maxlength: "256",
                oninput: move |event| { filters.write().q = event.value(); onchange.call(()); } }
            input { id: "network-port", class: "port", r#type: "number", min: "1", max: "65535", placeholder: "Port", "aria-label": "Port",
                value: "{current.port}",
                oninput: move |event| { filters.write().port = event.value(); onchange.call(()); } }
            div { class: "net-time",
                label { class: "net-when", r#for: "network-since", "Since" }
                input { id: "network-since", class: "when", r#type: "datetime-local", "aria-label": "Since", value: "{since}",
                    onchange: move |event| { since.set(event.value()); filters.write().since = datetime_ms(&event.value()); onchange.call(()); } }
            }
            div { class: "net-time",
                label { class: "net-when", r#for: "network-until", "Until" }
                input { id: "network-until", class: "when", r#type: "datetime-local", "aria-label": "Until", value: "{until}",
                    onchange: move |event| { until.set(event.value()); filters.write().until = datetime_ms(&event.value()); onchange.call(()); } }
            }
            if let Some(tools) = tools { {tools} }
        }
    }
}
