use dioxus::prelude::*;
use firemage_webui_provider_api::text;
use firemage_webui_routes::{VmTab, navigate_vm_tab};
use serde_json::Value;

/// Run select for a Job's Serial Output and Network tabs: "#3, latest" opens the unscoped route,
/// an older run opens `#vms/{id}/runs/{run}/{tab}`. `runs` are newest first.
#[component]
pub fn RunPicker(id: String, tab: VmTab, runs: Vec<Value>, run: Option<String>) -> Element {
    let latest = runs.first().map(|row| text(row, "id")).unwrap_or_default();
    let latest_label = runs
        .first()
        .map(|row| option_label(row, true))
        .unwrap_or_else(|| "Latest run".into());
    let selected = run.filter(|run| *run != latest).unwrap_or_default();
    rsx! {
        div { class: "run-picker",
            label { r#for: "run-picker", "Run" }
            firemage_webui_component_controls::ResourceSelect { id: "run-picker", value: selected,
                placeholder: latest_label,
                options: runs.iter().skip(1).map(|row| (text(row, "id"), option_label(row, false))).collect(),
                onchange: move |value: String| {
                    navigate_vm_tab(&id, tab, Some(value.as_str()).filter(|v| !v.is_empty()));
                },
            }
        }
    }
}

fn option_label(row: &Value, latest: bool) -> String {
    let number = row["number"].as_u64().unwrap_or_default();
    if latest {
        format!("#{number}, latest")
    } else {
        format!("#{number}")
    }
}
