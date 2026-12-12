use dioxus::prelude::*;
use serde_json::{Value, json};

#[component]
pub(crate) fn SecretField(
    value: Value,
    original: Value,
    onchange: EventHandler<Option<Value>>,
    disabled: bool,
) -> Element {
    let initial = if value == original {
        "keep"
    } else if value.is_null() {
        "clear"
    } else {
        "set"
    };
    let mut mode = use_signal(|| initial);
    rsx! {
        select { id: "config-oidc_client_secret", value: mode(), disabled,
            onchange: move |event| { let selected = event.value(); mode.set(match selected.as_str() { "keep" => "keep", "clear" => "clear", _ => "set" }); onchange.call(match selected.as_str() {
                "keep" => (!original.is_null()).then(|| original.clone()),
                "clear" => None,
                _ => Some(json!("")),
            }); },
            option { value: "keep", selected: mode() == "keep", "Keep stored secret" }
            option { value: "set", selected: mode() == "set", "Set new secret" }
            option { value: "clear", selected: mode() == "clear", "Clear secret" }
        }
        if mode() == "set" {
            textarea { id: "config-oidc-secret-value", "aria-label": "New OIDC client secret", autocomplete: "off", spellcheck: "false", disabled, value: value.as_str().unwrap_or_default(), oninput: move |event| onchange.call(Some(json!(event.value()))) }
        }
    }
}
