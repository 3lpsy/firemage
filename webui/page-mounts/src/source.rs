use crate::{fields::Input, model::MountForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Notice};
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

/// Name and source identity; an edit keeps the source kind, location and bucket fixed.
/// `previous` is the stored name, which an edit may keep.
#[component]
pub fn SourceFields(
    mut form: Signal<MountForm>,
    editing: bool,
    owner: String,
    #[props(default)] previous: Option<String>,
) -> Element {
    let providers = use_resource(|| async { get("/v1/credential-providers").await });
    rsx! {
        Input { label: "Name", value: form().name, onchange: move |v| form.write().name = v }
        AliasHint { kind: "mount name", value: form().name, previous }
        label { class: "field", r#for: "mount-source", span { "Source" }
            select { id: "mount-source", disabled: editing, value: form().kind, onchange: move |e| form.write().kind = e.value(),
                for (kind, label) in crate::summary::SOURCE_KINDS {
                    option { value: kind, selected: form().kind == kind, "{label}" }
                }
            }
        }
        if editing { p { class: "small muted", "Create another mount to use a different directory or bucket prefix." } }
        match form().kind.as_str() {
            "local" => rsx! { Input { label: "Host directory", disabled: editing, value: form().path, onchange: move |v| form.write().path = v }
                p { class: "small muted", "The directory must match an allowed host path prefix." }
            },
            "remote" => rsx! { Input { label: "Endpoint name", disabled: editing, value: form().endpoint_id, onchange: move |v| form.write().endpoint_id = v }
                p { class: "small muted", "Connect a local directory with the CLI. VMs wait for the client before starting." }
            },
            _ => rsx! {
                Input { label: "Endpoint URL", disabled: editing, value: form().endpoint, onchange: move |v| form.write().endpoint = v }
                div { class: "form-grid",
                    Input { label: "Region", value: form().region, onchange: move |v| form.write().region = v }
                    Input { label: "Bucket", disabled: editing, value: form().bucket, onchange: move |v| form.write().bucket = v }
                }
                Input { label: "Prefix", disabled: editing, value: form().prefix, onchange: move |v| form.write().prefix = v }
                div { class: "field", label { r#for: "mount-provider", "Credential provider" }
                    firemage_webui_component_controls::ResourceSelect { id: "mount-provider", value: form().provider, placeholder: "Choose AWS provider", unavailable_disabled: true,
                        options: providers.read().as_ref().and_then(|r|r.as_ref().ok()).and_then(Value::as_array).into_iter().flatten().filter(|row| row["owner_id"] == owner && matches!(row["source"]["kind"].as_str(), Some("stored-aws" | "ec2-imds-v2"))).map(|row|(text(row,"id"),text(row,"name"))).collect(),
                        onchange: move |id| form.write().provider = id,
                    }
                }
                if let Some(Err(message)) = providers.read().as_ref() { Notice { message: message.clone() } }
                firemage_webui_component_controls::ResourceConnectionField { id: "mount-connection", owner: owner.clone(), value: form().connection, onchange: move |value| form.write().connection=Some(value) }
                p { class: "small muted", "Credentials stay on the server. Instance profiles require host permission." }
            },
        }
    }
}
