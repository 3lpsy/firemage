//! Literal or write-only secret-reference form control.
use dioxus::prelude::*;
use firemage_webui_component_controls::SecretFieldLabel;
use firemage_webui_provider_api::{get, text};
use serde_json::{Value, json};

#[component]
pub fn ValueSource(
    label: String,
    id: String,
    value: Value,
    onchange: EventHandler<Value>,
    #[props(default)] prefix: bool,
    #[props(default)] plain_text: bool,
) -> Element {
    let mut secrets = use_resource(|| async { get("/v1/secrets").await });
    let is_secret = value.is_object();
    let literal_id = format!("{id}-literal");
    let secret_id = format!("{id}-secret");
    let mode_id = format!("{id}-mode");
    let prefix_id = format!("{id}-prefix");
    let secret_value = value.clone();
    let prefix_value = value.clone();
    rsx! {
        fieldset { class: "value-source",
            legend { "{label}" }
            div { class: "radio-group",
                label { input { r#type: "radio", name: "{mode_id}", checked: !is_secret, onchange: move |_| onchange.call(json!("")) } "Plain value" }
                label { input { r#type: "radio", name: "{mode_id}", checked: is_secret, onchange: move |_| onchange.call(json!({"secret":""})) } "Sensitive secret" }
            }
            if is_secret {
                div { class: "field",
                    SecretFieldLabel { id: secret_id.clone(), label: "Secret name", onrefresh: move |_| secrets.restart() }
                    firemage_webui_component_controls::ResourceSelect {
                        id: secret_id.clone(), value: text(&value, "secret"), required: true, placeholder: "Choose a secret",
                        options: secrets.read().as_ref().and_then(|r| r.as_ref().ok()).and_then(Value::as_array).into_iter().flatten().map(|row| { let name = text(row, "name"); (name.clone(), name) }).collect(),
                        onchange: move |name| { let mut value = secret_value.clone(); value["secret"] = json!(name); onchange.call(value); },
                    }
                }
                if let Some(Err(error)) = secrets.read().as_ref() {
                    p { class: "small", role: "alert", "Unable to load secrets: {error}" }
                }
                if prefix {
                    label { class: "field", r#for: "{prefix_id}", span { "Prefix before secret (optional)" }
                        input { id: "{prefix_id}", value: r#"{text(&value, "prefix")}"#, placeholder: "Bearer ",
                            oninput: move |event| { let mut value = prefix_value.clone(); value["prefix"] = json!(event.value()); onchange.call(value); }
                        }
                    }
                }
            } else {
                if !plain_text { p { class: "small muted", "Plain values are stored in VM configuration. Use a secret to keep credentials write-only." } }
                label { class: "field", r#for: "{literal_id}", span { "Value" }
                    input { id: "{literal_id}", r#type: if plain_text { "text" } else { "password" }, value: value.as_str().unwrap_or_default(),
                        oninput: move |event| onchange.call(json!(event.value())),
                    }
                }
            }
        }
    }
}
