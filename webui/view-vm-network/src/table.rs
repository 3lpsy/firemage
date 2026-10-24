use crate::{markers, rows};
use dioxus::prelude::*;
use firemage_webui_routes::NetworkTab;
use serde_json::Value;
use std::collections::BTreeSet;

/// Right-aligned numeric columns, matching their `num` cells.
const NUMERIC: &[&str] = &["IN", "OUT", "BYTES", "DURATION", "SENT / RECEIVED"];

/// Column headers per sub tab; Proxy carries a trailing expander column.
pub fn columns(tab: NetworkTab) -> &'static [&'static str] {
    match tab {
        NetworkTab::Flows => &[
            "TIME", "PROTO", "SRC", "DST", "PORT", "HOST", "IN", "OUT", "VERDICT", "RULE",
        ],
        NetworkTab::Proxy => &[
            "TIME",
            "PROTOCOL",
            "HOST / PATH",
            "STATUS",
            "SENT / RECEIVED",
            "DURATION",
            "",
        ],
        NetworkTab::Tunnels => &["NAME", "TARGET", "OPENED", "CLOSED", "IN", "OUT"],
        NetworkTab::Dns => &["TIME", "NAME", "TYPE", "RCODE", "ANSWERS", "VERDICT"],
        NetworkTab::Service => &[],
    }
}

/// Event rows for one sub tab; markers span the full width and proxy rows expand to headers.
#[component]
pub fn Table(tab: NetworkTab, events: Vec<Value>) -> Element {
    let mut expanded = use_signal(BTreeSet::<i64>::new);
    let width = columns(tab).len();
    rsx! {
        div { class: "net-table-scroll",
        table { class: "net-table",
            thead { tr {
                for (index, column) in columns(tab).iter().enumerate() {
                    th { key: "{index}",
                        class: if column.is_empty() { "expander" } else if NUMERIC.contains(column) { "num" } else { "" },
                        "{column}" }
                }
            } }
            tbody {
                for event in events {
                    {
                        let id = event["id"].as_i64().unwrap_or_default();
                        if event["kind"] == "marker" {
                            let detail = &event["detail"];
                            rsx! {
                                tr { key: "{id}", class: if markers::is_boundary(detail) { "marker boundary" } else { "marker" },
                                    td { colspan: "{width}",
                                        if markers::is_boundary(detail) { b { "{markers::label(detail)}" } "{rows::when(&event)}" }
                                        else { "{markers::label(detail)}" }
                                    }
                                }
                            }
                        } else {
                            let open = expanded().contains(&id);
                            rsx! {
                                match tab {
                                    NetworkTab::Flows => rows::flow(&event),
                                    NetworkTab::Proxy => rows::http(&event, open, EventHandler::new(move |_| {
                                        let mut set = expanded();
                                        if !set.remove(&id) { set.insert(id); }
                                        expanded.set(set);
                                    })),
                                    NetworkTab::Tunnels => rows::tunnel(&event),
                                    NetworkTab::Dns => rows::dns(&event),
                                    NetworkTab::Service => rsx! {},
                                }
                                if tab == NetworkTab::Proxy && open {
                                    tr { key: "{id}-detail", class: "detail mount-detail-row", td { colspan: "{width}", {rows::http_detail(&event)} } }
                                }
                            }
                        }
                    }
                }
            }
        }
        }
    }
}
