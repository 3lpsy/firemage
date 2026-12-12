use dioxus::prelude::*;
use firemage_webui_component_controls::Modal;
use firemage_webui_provider_api::pretty;
use serde_json::Value;

/// "View" table link that opens the run's recorded overrides JSON in a dialog.
#[component]
pub fn Overrides(number: String, overrides: Value) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        button { class: "table-link", r#type: "button", "aria-label": "View run #{number} overrides",
            onclick: move |_| open.set(true), "View" }
        if open() {
            Modal { title: "Run #{number} overrides", onclose: move |_| open.set(false),
                pre { class: "console", "{pretty(&overrides)}" }
            }
        }
    }
}
