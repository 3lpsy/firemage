use crate::endpoints::Endpoints;
use dioxus::prelude::*;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_component_controls::Info;

#[component]
pub(crate) fn ProxyDetails(
    endpoints: Vec<String>,
    help_title: String,
    help: Element,
    environment_id: String,
    environment: String,
    facts: Element,
    actions: Option<Element>,
) -> Element {
    rsx! {
        dl { class: "key-values",
            dt { span { class: "inline-info", "Proxy URL" Info { title: help_title, {help} } } }
            dd { Endpoints { values: endpoints } }
            {facts}
        }
        h4 { "Environment variables" }
        CodeView { id: environment_id, syntax: Syntax::Shell, source: environment }
        if let Some(actions) = actions { div { class: "actions wrap", {actions} } }
    }
}
