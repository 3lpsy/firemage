use crate::{filters::LogFilters, sources::SourcesMenu};
use dioxus::prelude::*;
use firemage_webui_component_controls::TimeBound;
use firemage_wire_vm_log::{VM_LOG_MAX_SEARCH, VmLogLevel, VmLogOrder, VmLogSummary};

const LEVELS: [(VmLogLevel, &str); 4] = [
    (VmLogLevel::Error, "Error"),
    (VmLogLevel::Warn, "Warn and up"),
    (VmLogLevel::Info, "Info and up"),
    (VmLogLevel::Debug, "Debug and up"),
];

/// Sources, minimum level, search, time window and sort, in Network Flows' filter row.
#[component]
pub fn FilterRow(filters: Signal<LogFilters>, counts: Option<VmLogSummary>) -> Element {
    let current = filters();
    rsx! {
        div { class: "net-tools vm-log-filters",
            SourcesMenu { filters, counts }
            select { id: "vm-log-level", "aria-label": "Minimum level",
                onchange: move |event| {
                    if let Some((level, _)) = LEVELS.iter().find(|(level, _)| level.as_str() == event.value()) {
                        filters.write().level = *level;
                    }
                },
                for (level, label) in LEVELS {
                    option { value: level.as_str(), selected: current.level == level, "{label}" }
                }
            }
            input { id: "vm-log-q", class: "text", r#type: "search", placeholder: "Search messages and fields",
                "aria-label": "Search messages and fields", maxlength: "{VM_LOG_MAX_SEARCH}", value: "{current.q}",
                oninput: move |event| filters.write().q = event.value() }
            TimeBound { id: "vm-log-since", label: "Since", value: current.since,
                onchange: move |value| filters.write().since = value }
            TimeBound { id: "vm-log-until", label: "Until", value: current.until,
                onchange: move |value| filters.write().until = value }
            select { id: "vm-log-order", "aria-label": "Sort",
                onchange: move |event| {
                    filters.write().order = if event.value() == "desc" { VmLogOrder::Desc } else { VmLogOrder::Asc };
                },
                option { value: "asc", selected: current.order == VmLogOrder::Asc, "Oldest first" }
                option { value: "desc", selected: current.order == VmLogOrder::Desc, "Newest first" }
            }
        }
    }
}
