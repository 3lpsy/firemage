use crate::{overrides::Overrides, selection};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Pager, Status, size, use_pagination};
use firemage_webui_provider_api::{text, timestamp};
use serde_json::Value;
use std::collections::BTreeSet;

/// Run rows, newest first. Clicking a row opens its serial output; the checkbox column and
/// per-row delete feed the shared selection.
#[component]
pub fn Runs(
    id: String,
    runs: Vec<Value>,
    deletable: Vec<String>,
    selected: Signal<BTreeSet<String>>,
    admin: bool,
    ondelete: EventHandler<String>,
) -> Element {
    let pagination = use_pagination(id.clone());
    let count = runs.len();
    let visible = pagination.slice(&runs);
    let deletable = deletable
        .into_iter()
        .filter(|id| visible.iter().any(|run| run["id"].as_str() == Some(id)))
        .collect::<Vec<_>>();
    let all_chosen = selection::is_all_selected(&selected(), &deletable);
    let toggle_all = deletable.clone();
    rsx! {
        table { class: "run-table",
            thead { tr {
                if admin {
                    th { class: "check",
                        input { r#type: "checkbox", "aria-label": "Select finished runs on this page", checked: all_chosen, disabled: deletable.is_empty(),
                            onchange: move |_| { let next = selection::toggle_all(&selected(), &toggle_all); selected.set(next); } }
                    }
                }
                th { "RUN" } th { "STATE" } th { "STARTED" } th { "FINISHED" } th { "EXIT" } th { "DISK USAGE" } th { "NETWORK" } th { "OVERRIDES" }
                th { "aria-label": "Actions" }
            } }
            tbody {
                for run in visible.iter().cloned() {
                    {
                        let run_id = text(&run, "id");
                        let href = format!("#{}", firemage_webui_routes::vm_tab_path(&id, firemage_webui_routes::VmTab::Serial, Some(&run_id)));
                        let is_deletable = selection::is_deletable(&run);
                        let checked = selected().contains(&run_id);
                        let check_id = run_id.clone();
                        let delete_id = run_id.clone();
                        rsx! {
                            tr { key: "{run_id}", class: if checked { "vm-row selected" } else { "vm-row" },
                                onclick: { let href = href.clone(); move |_| { if let Some(window) = web_sys::window() { let _ = window.location().set_hash(href.trim_start_matches('#')); } } },
                                if admin {
                                    td { class: "check", onclick: move |event| event.stop_propagation(),
                                        input { r#type: "checkbox", "aria-label": format!("Select run {}", run["number"]), checked, disabled: !is_deletable,
                                            onchange: move |_| { let next = selection::toggle(&selected(), &check_id); selected.set(next); } }
                                    }
                                }
                                td { a { class: "table-link", href: href.clone(), onclick: move |event| event.stop_propagation(), "#{run[\"number\"]}" } }
                                td { Status { value: text(&run, "state") } }
                                td { "{timestamp(&run[\"started_at\"])}" }
                                td { if run["finished_at"].is_null() { "—" } else { "{timestamp(&run[\"finished_at\"])}" } }
                                td { class: "mono", if let Some(code) = run["exit_code"].as_i64() { "{code}" } else { "—" } }
                                td { onclick: move |event| event.stop_propagation(), crate::disk_usage::DiskUsage { run: run.clone() } }
                                td { class: "mono", "{run[\"network_rows\"].as_u64().unwrap_or(0)} / {size(run[\"network_bytes\"].as_u64().unwrap_or(0))}" }
                                td { onclick: move |event| event.stop_propagation(),
                                    if run["overrides"].is_object() {
                                        Overrides { number: run["number"].to_string(), overrides: run["overrides"].clone() }
                                    }
                                }
                                td { class: "vm-row-chevron", onclick: move |event| event.stop_propagation(),
                                    if admin {
                                        button { class: "icon-button", r#type: "button", title: if is_deletable { "Delete run" } else { "Stop the VM before deleting this run" },
                                            "aria-label": format!("Delete run {}", run["number"]), disabled: !is_deletable,
                                            onclick: move |_| ondelete.call(delete_id.clone()), Icon { name: "close", size: 16 } }
                                    }
                                    if let Some(error) = run["error"].as_str() { span { class: "small muted", title: "{error}", "Error" } }
                                }
                            }
                        }
                    }
                }
            }
        }
        Pager { pagination, total: count, label: "VM run pages" }
    }
}
