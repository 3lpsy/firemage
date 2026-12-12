use crate::format::{clock, highlight, inline_fields, level_label};
use dioxus::prelude::*;
use firemage_wire_vm_log::VmLogRecord;

/// Text with the search matches marked.
#[component]
fn Marked(text: String, needle: String) -> Element {
    rsx! {
        for (run, matched) in highlight(&text, &needle) {
            if matched { mark { "{run}" } } else { "{run}" }
        }
    }
}

/// One log line; a line with fields expands to all of them under its message.
#[component]
pub fn LogLine(
    record: VmLogRecord,
    needle: String,
    open: bool,
    ontoggle: EventHandler<()>,
) -> Element {
    let level = record.level.as_str();
    let has_fields = !record.fields.is_empty();
    let label = format!("Toggle line {} fields", record.seq);
    rsx! {
        div { class: "vm-log-line {level}",
            if has_fields {
                button { class: "vm-log-chevron", r#type: "button", title: "{label}", "aria-label": "{label}",
                    "aria-expanded": if open { "true" } else { "false" },
                    onclick: move |_| ontoggle.call(()),
                    if open { "▾" } else { "▸" }
                }
            } else {
                span {}
            }
            span { class: "vm-log-time", "{clock(record.at)}" }
            span { class: "vm-log-level {level}", "{level_label(record.level)}" }
            span { class: "vm-log-source", "{record.source.as_str()}" }
            span { class: "vm-log-message",
                Marked { text: record.message.clone(), needle: needle.clone() }
                if !open && has_fields {
                    span { class: "vm-log-kv",
                        for (key, value) in inline_fields(&record) {
                            " " em { "{key}" } "=" Marked { text: value.to_owned(), needle: needle.clone() }
                        }
                    }
                }
            }
        }
        if open {
            dl { class: "vm-log-fields",
                for (key, value) in record.fields.iter() {
                    dt { "{key}" }
                    dd { Marked { text: value.clone(), needle: needle.clone() } }
                }
            }
        }
    }
}
