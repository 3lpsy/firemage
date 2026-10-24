use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource};
use serde_json::Value;

pub(crate) fn values(value: &Value, list: &str, fallback: &str) -> Vec<String> {
    let mut endpoints: Vec<String> = value[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    if endpoints.is_empty()
        && let Some(endpoint) = value[fallback].as_str().filter(|value| !value.is_empty())
    {
        endpoints.push(endpoint.to_owned());
    }
    endpoints
}

#[component]
pub(crate) fn Endpoints(values: Vec<String>) -> Element {
    rsx! {
        for endpoint in values {
            div { class: "egress-endpoint",
                code { "{endpoint}" }
                CopyButton { source: CopySource::Text(endpoint), label: "Copy endpoint" }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/endpoints_tests.rs"]
mod tests;
