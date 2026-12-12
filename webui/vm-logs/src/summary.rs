use crate::format::clock_seconds;
use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource, Icon};
use firemage_wire_vm_log::{VmLogLevel, VmLogSummary};
use serde_json::Value;

/// Totals of the whole log, the Job's run, and Copy, Download and Clear.
#[component]
pub fn SummaryLine(
    totals: Option<VmLogSummary>,
    run: Option<Value>,
    copy_text: String,
    export_href: String,
    filename: String,
    can_clear: bool,
    onclear: EventHandler<()>,
) -> Element {
    let level = |level| {
        totals
            .as_ref()
            .and_then(|t: &VmLogSummary| t.by_level.get(&level).copied())
            .unwrap_or_default()
    };
    let errors = level(VmLogLevel::Error);
    let warnings = level(VmLogLevel::Warn);
    let run_number = run.as_ref().and_then(|run| run["number"].as_u64());
    let run_started = run.as_ref().and_then(|run| run["started_at"].as_i64());
    rsx! {
        div { class: "vm-log-head",
            div { class: "vm-log-summary",
                if let Some(totals) = totals.as_ref() {
                    span { b { class: if errors > 0 { "red" }, "{errors}" } if errors == 1 { " error" } else { " errors" } }
                    span { b { class: if warnings > 0 { "yellow" }, "{warnings}" } if warnings == 1 { " warning" } else { " warnings" } }
                    span { b { "{totals.total}" } if totals.total == 1 { " line" } else { " lines" } }
                    if let Some(first) = totals.first_at {
                        span { "first " b { "{clock_seconds(first)}" } }
                    }
                }
                if let Some(number) = run_number {
                    span { "run " b { "#{number}" }
                        if let Some(started) = run_started { " since {clock_seconds(started * 1000)}" }
                    }
                }
            }
            div { class: "vm-log-actions",
                CopyButton { source: CopySource::Text(copy_text), label: "Copy visible lines" }
                a { class: "button", href: "{export_href}", download: "{filename}",
                    title: "Download the filtered lines as JSON lines",
                    Icon { name: "download", size: 16 } "Download"
                }
                if can_clear {
                    button { class: "danger", r#type: "button", onclick: move |_| onclear.call(()), "Clear" }
                }
            }
        }
    }
}
