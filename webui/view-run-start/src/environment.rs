use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;
use firemage_webui_component_value_source::ValueSource;
use serde_json::{Value, json};

/// Environment overrides as name/value rows; keys merge over the VM's environment.
#[component]
pub fn EnvironmentRows(rows: Signal<Vec<(String, Value)>>) -> Element {
    rsx! {
        div { class: "run-start-environment",
            p { class: "small muted", "Merged over the VM environment: a matching name replaces the VM's value, other variables are kept." }
            for (index, (name, value)) in rows().into_iter().enumerate() {
                div { class: "run-start-row", key: "{index}",
                    label { class: "field", r#for: "run-env-name-{index}",
                        span { "Name" }
                        input { id: "run-env-name-{index}", value: "{name}", placeholder: "VARIABLE",
                            oninput: move |event| rows.write()[index].0 = event.value() }
                    }
                    ValueSource { label: "Value", id: format!("run-env-value-{index}"), value: value.clone(),
                        onchange: move |value: Value| rows.write()[index].1 = value }
                    button { class: "icon-button", r#type: "button", "aria-label": "Remove environment override", onclick: move |_| { rows.write().remove(index); }, Icon { name: "close", size: 16 } }
                }
            }
            button { r#type: "button", onclick: move |_| rows.write().push((String::new(), json!(""))), "+ Add variable" }
        }
    }
}
