use dioxus::prelude::*;
use firemage_webui_component_controls::SecretFieldLabel;
use serde_json::Value;

#[component]
pub fn Input(
    id: String,
    label: String,
    value: String,
    onchange: EventHandler<String>,
    #[props(default)] placeholder: String,
    #[props(default)] number: bool,
) -> Element {
    rsx! {label{class:"field",r#for:id.clone(),span{"{label}"}input{id,value,r#type:if number{"number"}else{"text"},placeholder,oninput:move|event|onchange.call(event.value())}}}
}
#[component]
pub fn SecretChoice(
    id: String,
    label: String,
    value: String,
    secrets: Vec<Value>,
    onchange: EventHandler<String>,
    onrefresh: EventHandler<()>,
) -> Element {
    rsx! {div{class:"field",SecretFieldLabel{id:id.clone(),label,onrefresh}
        firemage_webui_component_controls::ResourceSelect { id, value,
            placeholder: "Choose a secret",
            options: secrets.iter().filter_map(|row| row["name"].as_str().map(|name| (name.to_owned(), name.to_owned()))).collect(),
            onchange,
        }
    }}
}
