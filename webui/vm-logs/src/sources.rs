use crate::filters::LogFilters;
use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;
use firemage_wire_vm_log::{VmLogSource, VmLogSummary};

/// Sources offered in the menu: those the log holds plus any still selected; every source
/// before the counts arrive.
pub fn listed_sources(counts: Option<&VmLogSummary>, filters: &LogFilters) -> Vec<VmLogSource> {
    let Some(counts) = counts else {
        return VmLogSource::ALL.to_vec();
    };
    VmLogSource::ALL
        .into_iter()
        .filter(|source| {
            counts.by_source.get(source).is_some_and(|count| *count > 0)
                || filters.sources.contains(source)
        })
        .collect()
}

pub fn sources_label(filters: &LogFilters, listed: &[VmLogSource]) -> String {
    let shown = listed
        .iter()
        .filter(|s| filters.is_source_shown(**s))
        .count();
    if filters.sources.is_empty() || shown == listed.len() {
        "All sources".into()
    } else {
        format!("{shown} of {} sources", listed.len())
    }
}

/// The sources multi-select; `counts` ignore the source filter, so each shows what it adds.
#[component]
pub fn SourcesMenu(filters: Signal<LogFilters>, counts: Option<VmLogSummary>) -> Element {
    let mut open = use_signal(|| false);
    let current = filters();
    let listed = listed_sources(counts.as_ref(), &current);
    let label = sources_label(&current, &listed);
    rsx! {
        div { class: "vm-log-sources",
            onkeydown: move |event| if event.key() == Key::Escape { open.set(false) },
            button { id: "vm-log-sources", r#type: "button", "aria-haspopup": "true",
                "aria-expanded": if open() { "true" } else { "false" },
                onclick: move |_| open.toggle(),
                span { "{label}" }
                Icon { name: "chevron-down", size: 14 }
            }
            if open() {
                div { class: "vm-log-sources-backdrop", onclick: move |_| open.set(false) }
                div { class: "vm-log-sources-menu", role: "group", "aria-label": "Sources",
                    for source in listed.clone() {
                        label {
                            input { r#type: "checkbox", checked: current.is_source_shown(source),
                                onchange: {
                                    let listed = listed.clone();
                                    move |_| filters.write().toggle_source(source, &listed)
                                }
                            }
                            "{source.as_str()}"
                            span { class: "count",
                                "{counts.as_ref().and_then(|c| c.by_source.get(&source)).copied().unwrap_or_default()}"
                            }
                        }
                    }
                }
            }
        }
    }
}
