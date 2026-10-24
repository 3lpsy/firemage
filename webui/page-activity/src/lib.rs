//! Recorded control-plane changes.
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{get, timestamp};
#[component]
pub fn Activity() -> Element {
    let mut refresh = use_signal(|| 0);
    let pagination = use_pagination(String::new());
    let rows = use_resource(move || {
        let _ = refresh();
        let page = *pagination.state.read();
        async move {
            get(&format!(
                "/v1/activity/page?page={}&per_page={}",
                page.page, page.size
            ))
            .await
        }
    });
    rsx! {
        div { class: "heading",
            div {
                div { class: "eyebrow", "OBSERVABILITY" }
                h1 { "Activity" }
            }
            button { class: "icon-button", title: "Refresh activity", "aria-label": "Refresh activity", onclick: move |_| refresh += 1, Icon { name: "refresh", size: 16 } }
        }
        match rows.read().as_ref() {
            Some(Ok(value)) => rsx! {
                if value["items"].as_array().is_none_or(Vec::is_empty) {
                    Empty {
                        title: "No activity yet",
                        description: "VM, network, account, and configuration changes appear here.",
                    }
                } else {
                    table {
                        thead {
                            tr {
                                th { "TIME" }
                                th { "ACTOR" }
                                th { "ACTION" }
                                th { "RESOURCE" }
                            }
                        }
                        tbody {
                            for row in value["items"].as_array().map_or(&[][..], Vec::as_slice) {
                                tr {
                                    td { class: "mono small", {timestamp(&row["at"])} }
                                    td { r#"{row["actor"].as_str().unwrap_or_default()}"# }
                                    td {
                                        strong { r#"{row["action"].as_str().unwrap_or_default()}"# }
                                    }
                                    td { class: "mono small", r#"{row["resource"].as_str().unwrap_or_default()}"# }
                                }
                            }
                        }
                    }
                }
                Pager { pagination, total: value["total"].as_u64().unwrap_or(0) as usize, resource_total: value["resource_total"].as_u64().unwrap_or(0) as usize, busy: rows.pending() }
            },
            Some(Err(e)) => rsx! {
                Notice { message: e.clone() }
            },
            None => rsx! {
                p { class: "muted", "Loading activity…" }
            },
        }
    }
}
