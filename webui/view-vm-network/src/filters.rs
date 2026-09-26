use crate::query::{Filters, datetime_ms};
use dioxus::prelude::*;

/// Verdict, text, port and time window inputs; every change resets paging in the parent.
#[component]
pub fn FilterRow(filters: Signal<Filters>, onchange: EventHandler<()>) -> Element {
    let mut since = use_signal(String::new);
    let mut until = use_signal(String::new);
    let current = filters();
    rsx! {
        div { class: "net-tools",
            select { id: "network-verdict", "aria-label": "Verdict", value: "{current.verdict}",
                onchange: move |event| { filters.write().verdict = event.value(); onchange.call(()); },
                option { value: "", "All verdicts" }
                option { value: "allowed", "Allowed" }
                option { value: "proxied", "Proxied" }
                option { value: "denied", "Denied" }
                option { value: "failed", "Failed" }
            }
            input { id: "network-q", class: "text", r#type: "search", placeholder: "host, address, path", "aria-label": "Filter text",
                value: "{current.q}", maxlength: "256",
                oninput: move |event| { filters.write().q = event.value(); onchange.call(()); } }
            input { id: "network-port", class: "port", r#type: "number", min: "1", max: "65535", placeholder: "Port", "aria-label": "Port",
                value: "{current.port}",
                oninput: move |event| { filters.write().port = event.value(); onchange.call(()); } }
            label { class: "net-when", r#for: "network-since", "Since" }
            input { id: "network-since", class: "when", r#type: "datetime-local", "aria-label": "Since", value: "{since}",
                onchange: move |event| { since.set(event.value()); filters.write().since = datetime_ms(&event.value()); onchange.call(()); } }
            label { class: "net-when", r#for: "network-until", "Until" }
            input { id: "network-until", class: "when", r#type: "datetime-local", "aria-label": "Until", value: "{until}",
                onchange: move |event| { until.set(event.value()); filters.write().until = datetime_ms(&event.value()); onchange.call(()); } }
        }
    }
}
