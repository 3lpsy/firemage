use dioxus::prelude::*;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_provider_api::pretty;
use serde_json::Value;

/// Active settings and the settings after a restart, as highlighted JSON.
#[component]
pub(crate) fn Effective(config: Value) -> Element {
    rsx! {
        h3 { "Active settings" }
        CodeView {
            id: "config-effective-active",
            source: pretty(&config["effective"]),
            syntax: Syntax::Json,
            class: "config-effective",
        }
        h3 { "After restart" }
        CodeView {
            id: "config-effective-restart",
            source: pretty(&config["effective_after_restart"]),
            syntax: Syntax::Json,
            class: "config-effective",
        }
    }
}
