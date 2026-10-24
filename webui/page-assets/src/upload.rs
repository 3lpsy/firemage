use crate::source::{SourceFields, SourceForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, request, upload_post};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{FileAssetLimits, FileAssetUpload, ensure_alias};
use serde_json::json;

#[component]
pub fn AddAsset(onclose: EventHandler<()>, onsaved: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut limits = use_resource(|| async {
        serde_json::from_value::<FileAssetLimits>(get("/v1/assets/limits").await?)
            .map_err(|error| format!("Could not read asset size limit: {error}"))
    });
    let maximum = limits
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|limits| limits.max_bytes);
    let limit_label = maximum.map(size).unwrap_or_else(|| "Loading…".into());
    let mut source = use_signal(|| "upload");
    let alias = use_signal(String::new);
    let mut filename = use_signal(String::new);
    let remote_filename = use_signal(String::new);
    let mut source_form = use_signal(SourceForm::default);
    let owner = firemage_webui_provider_api::text(&auth.session.read()["user"], "id");
    let mut bytes = use_signal(|| None::<std::rc::Rc<Vec<u8>>>);
    let reading = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! {
        Modal { title: "Add asset", onclose: move |_| { if !busy() && !reading() { onclose.call(()); } },
            form { id: "asset-upload-section", class: "modal-form", onsubmit: move |event| {
                event.prevent_default();
                if busy() || reading() || maximum.is_none() { return; }
                let is_remote = source() != "upload";
                let is_git = source() == "git";
                let input = FileAssetUpload { alias: alias(), filename: if is_remote { remote_filename() } else { filename() } };
                if let Err(message) = ensure_alias("asset alias", &input.alias).and_then(|_| if is_git { Ok(()) } else { input.validate() }) { error.set(message.to_string()); return; }
                let body = if is_remote { None } else { bytes.read().clone() };
                if !is_remote && body.is_none() { error.set("Choose a file to upload.".into()); return; }
                let mut download = match source_form.read().body() {
                    Ok(value) => value, Err(message) if is_remote => { error.set(message); return; }, Err(_) => json!({}),
                };
                download["alias"] = json!(input.alias);
                if !is_git { download["filename"] = json!(input.filename); }
                if is_remote {
                    let validation = if is_git {
                        serde_json::from_value::<firemage_wire::FileAssetGitImport>(download.clone()).map_err(|e|e.to_string()).and_then(|input|input.validate().map_err(|e|e.to_string()))
                    } else {
                        serde_json::from_value::<firemage_wire::FileAssetImport>(download.clone()).map_err(|e|e.to_string()).and_then(|input|input.validate().map_err(|e|e.to_string()))
                    };
                    if let Err(message) = validation { error.set(message); return; }
                }
                let path = format!("/v1/assets?alias={}&filename={}", encode(&input.alias), encode(&input.filename));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    let result = if let Some(body) = body {
                        upload_post(&path, &body, &auth.csrf()).await
                    } else {
                        request("POST", if is_git { "/v1/assets/git" } else { "/v1/assets/import" }, Some(download), &auth.csrf()).await
                    };
                    match result { Ok(_) => onsaved.call(()), Err(message) => error.set(message) }
                    busy.set(false);
                });
            },
                div { class: "modal-form-body",
                    Notice { message: error() }
                    if let Some(Err(message)) = limits.read().as_ref() {
                        Notice { message: message.clone() }
                        button { r#type: "button", onclick: move |_| limits.restart(), "Retry asset limit" }
                    }
                    fieldset { disabled: busy() || reading(),
                        legend { "Source" }
                        div { class: "radio-group",
                            for (value, label) in [("upload", "Upload file"), ("remote", "Remote URL"), ("git", "Git repository")] {
                                label {
                                    input { r#type: "radio", name: "asset-source", checked: source() == value,
                                        onchange: move |_| { source.set(value); source_form.write().is_git = value == "git"; error.set(String::new()); bytes.set(None); filename.set(String::new()); }
                                    }
                                    "{label}"
                                }
                            }
                        }
                    }
                    if source() == "upload" {
                        crate::replace::FilePicker { id: "asset-file", maximum, disabled: busy(), reading,
                            onfile: move |result: crate::replace::FileRead| match result {
                                Ok((name, value)) => { filename.set(name); bytes.set(Some(value)); error.set(String::new()); }
                                Err(message) => { bytes.set(None); filename.set(String::new()); error.set(message); }
                            }
                        }
                    } else {
                        if source() == "remote" {
                            Field { label: "Filename", id: "asset-import-filename", value: remote_filename, required: true, disabled: busy(), placeholder: "config.toml" }
                        }
                        SourceFields { form: source_form, owner, disabled: busy() }

                    }
                    crate::editor::AliasField { id: "asset-alias", value: alias, disabled: busy() || reading() }
                    p { class: "small muted", "Maximum file size: {limit_label}." }
                }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy() || reading(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || reading() || maximum.is_none() || (source() == "upload" && bytes.read().is_none()),
                        if busy() { if source() == "git" { "Cloning…" } else if source() == "remote" { "Downloading…" } else { "Uploading…" } } else if reading() { "Reading file…" } else { "Add asset" }
                    }
                }
            }
        }
    }
}
