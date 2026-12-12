use base64::Engine;
use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;
use serde_json::{Value, json};

#[component]
pub fn FileFields(
    mut files: Signal<Vec<Value>>,
    index: usize,
    mut error: Signal<String>,
    mut reading: Signal<bool>,
) -> Element {
    let file = files.read()[index].clone();
    rsx! {
        fieldset { class: "egress-rule",
            legend { "Boot file {index + 1}" }
            div { class: "heading compact",
                label { class: "field", r#for: "boot-{index}-upload", span { "Upload a file" }
                    input { id: "boot-{index}-upload", r#type: "file", onchange: move |event| {
                        let Some(upload) = event.files().into_iter().next() else { return; };
                        if upload.size() > 4 * 1024 * 1024 { error.set("Boot uploads are limited to 4 MiB each in this editor.".into()); return; }
                        reading.set(true);
                        spawn(async move {
                            match upload.read_bytes().await {
                                Ok(bytes) => {
                                    if let Some(file) = files.write().get_mut(index) {
                                        file["content"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
                                        file["encoding"] = json!("base64");
                                        if file["path"].as_str().is_none_or(str::is_empty) { file["path"] = json!(upload.name()); }
                                    }
                                },
                                Err(message) => error.set(format!("Could not read file: {message}")),
                            }
                            reading.set(false);
                        });
                    } }
                }
            }
            FileField { files, index, name: "path", label: "Seed file name" }
            div { class: "field",
                div { class: "destination-field-label",
                    label { r#for: "boot-{index}-destination", "Destination in VM (optional)" }
                    button { r#type: "button", class: "icon-button danger subtle", title: "Remove boot file", "aria-label": "Remove boot file {index + 1}", onclick: move |_| { files.write().remove(index); }, Icon { name: "close" } }
                }
                input { id: "boot-{index}-destination", value: file["destination"].as_str().unwrap_or_default(), placeholder: "/etc/app/config.json",
                    oninput: move |event| files.write()[index]["destination"] = json!(event.value()) }
            }
            p { class: "small muted", "Leave destination empty to keep the file on the seed disk." }
            div { class: "file-ownership-fields",
                FileField { files, index, name: "uid", label: "UID", kind: "number" }
                FileField { files, index, name: "gid", label: "GID", kind: "number" }
                FileField { files, index, name: "_mode", label: "Permissions (octal)" }
            }
            div { class: "radio-group",
                for (encoding,label) in [("utf8","Text"),("base64","Base64")] {
                    label { input { r#type: "radio", name: "boot-{index}-encoding", checked: file["encoding"] == encoding,
                        onchange: move |_| files.write()[index]["encoding"] = json!(encoding),
                    } "{label}" }
                }
            }
            label { class: "field", r#for: "boot-{index}-content", span { "File contents" }
                textarea { class: "code-editor", id: "boot-{index}-content", rows: 5, value: file["content"].as_str().unwrap_or_default(),
                    oninput: move |event| files.write()[index]["content"] = json!(event.value()),
                }
            }
        }
    }
}
#[component]
fn FileField(
    mut files: Signal<Vec<Value>>,
    index: usize,
    name: &'static str,
    label: &'static str,
    #[props(default = "text")] kind: &'static str,
) -> Element {
    let value = match &files.read()[index][name] {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        _ => String::new(),
    };
    rsx! { label { class: "field", r#for: "boot-{index}-{name}", span { "{label}" }
        input { id: "boot-{index}-{name}", r#type: kind, value, oninput: move |event| files.write()[index][name] = json!(event.value()) }
    } }
}
pub fn prepare(value: &Value, index: usize) -> Result<Value, String> {
    let mut file = value.clone();
    if file["path"].as_str().is_none_or(str::is_empty) {
        return Err(format!("Boot file {} needs a seed file name.", index + 1));
    }
    for name in ["uid", "gid"] {
        let value = file[name]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| file[name].as_u64().unwrap_or(0).to_string());
        file[name] = json!(
            value
                .parse::<u32>()
                .map_err(|_| format!("{name} must be a numeric guest ID."))?
        );
    }
    let mode = u32::from_str_radix(file["_mode"].as_str().unwrap_or("0644"), 8)
        .map_err(|_| "Use octal permissions such as 0644 or 0600.")?;
    if mode > 0o777 {
        return Err("File permissions must be between 0000 and 0777.".into());
    }
    file["mode"] = json!(mode);
    let fields = file.as_object_mut().ok_or("Boot file must be an object")?;
    fields.remove("_mode");
    match fields.get("destination").and_then(Value::as_str) {
        None | Some("") => {
            fields.remove("destination");
        }
        Some(path) if !path.starts_with('/') => {
            return Err("Guest destinations must be absolute paths.".into());
        }
        Some(_) => {}
    }
    Ok(file)
}
