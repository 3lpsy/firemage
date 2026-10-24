//! Reusable asset selection and per-VM destination fields.
mod form;
mod picker;
mod policy;
mod secret;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_api::get;
use firemage_wire::FileAsset;
pub use form::{AttachmentForm, attachments, from_spec, secret_attachments};
pub use picker::AssetPicker;

#[component]
pub fn Attachments(mut value: Signal<Vec<AttachmentForm>>) -> Element {
    let mut rows = use_resource(|| async {
        let value = get("/v1/assets").await?;
        serde_json::from_value::<Vec<FileAsset>>(value).map_err(|e| e.to_string())
    });
    rsx! {
        section { class: "vm-attachments",
            div { class: "heading compact",
                h3 { "VM assets" }
                button { r#type: "button", class: "icon-button", title: "Refresh assets", "aria-label": "Refresh assets", onclick: move |_| rows.restart(), Icon { name: "refresh", size: 16 } }
            }
            match rows.read().as_ref() {
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                None => rsx! { p { "Loading assets…" } },
                _ => rsx! {},
            }
            for index in 0..value.read().len() {
                div { class: "attachment-row",
                    div { class: "attachment-fields",
                        label { class: "field", r#for: "attachment-source-{index}", span { "Source" }
                            select { id: "attachment-source-{index}", value: if value.read()[index].secret.is_some() { "secret" } else { "asset" },
                                onchange: move |event| {
                                    let mut forms = value.write(); let form = &mut forms[index];
                                    form.secret = if event.value() == "secret" { Some(String::new()) } else { None };
                                    form.asset_id.clear(); form.attachment_id = None; form.refresh = Default::default(); form.install = Default::default(); form.directory_mode = Default::default(); form.mode = if form.secret.is_some() { "0600" } else { "0644" }.into();
                                },
                                option { value: "asset", selected: value.read()[index].secret.is_none(), "Asset" }
                                option { value: "secret", selected: value.read()[index].secret.is_some(), "Secret" }
                            }
                        }
                        if value.read()[index].secret.is_some() { secret::SecretPicker { value, index } }
                        else { AssetPicker { id: "vm-asset-{index}", selected: value.read()[index].asset_id.clone(), rows: rows.read().as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default(), onselect: move |id| {
                            let is_remote = rows.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == id && row.source_kind != firemage_wire::AssetSourceKind::Uploaded));
                            let mut forms = value.write(); forms[index].asset_id = id;
                            if !is_remote { forms[index].refresh = Default::default(); }
                        } } }
                        div { class: "field",
                            div { class: "destination-field-label",
                                label { r#for: "asset-destination-{index}",
                                    if rows.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == value.read()[index].asset_id && row.source_kind == firemage_wire::AssetSourceKind::Git)) { "Destination folder in VM" } else { "Destination in VM" }
                                }
                                button { r#type: "button", class: "icon-button danger subtle", title: "Remove asset", "aria-label": "Remove asset {index + 1}", onclick: move |_| { value.write().remove(index); }, Icon { name: "close" } }
                            }
                            input { id: "asset-destination-{index}", required: true, placeholder: "/etc/app/config.json", value: "{value.read()[index].destination}", oninput: move |e| value.write()[index].destination = e.value() }
                        }
                    }
                    if value.read()[index].secret.is_none() {
                        policy::AttachmentPolicy { value, index,
                            is_remote: rows.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == value.read()[index].asset_id && row.source_kind != firemage_wire::AssetSourceKind::Uploaded)),
                            is_git: rows.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == value.read()[index].asset_id && row.source_kind == firemage_wire::AssetSourceKind::Git)),
                        }
                    }
                    details { summary { "File ownership and permissions" }
                        div { class: "file-ownership-fields",
                            label { class: "field", r#for: "asset-uid-{index}", span { "UID" } input { id: "asset-uid-{index}", r#type: "number", min: "0", required: true, value: "{value.read()[index].uid}", oninput: move |e| value.write()[index].uid = e.value() } }
                            label { class: "field", r#for: "asset-gid-{index}", span { "GID" } input { id: "asset-gid-{index}", r#type: "number", min: "0", required: true, value: "{value.read()[index].gid}", oninput: move |e| value.write()[index].gid = e.value() } }
                            label { class: "field", r#for: "asset-mode-{index}", span { "Permissions (octal)" } input { id: "asset-mode-{index}", required: true, value: "{value.read()[index].mode}", oninput: move |e| value.write()[index].mode = e.value() } }
                        }
                    }
                }
            }
            if value.read().is_empty() { p { class: "small muted", "No files or secrets attached." } }
            button { r#type: "button", onclick: move |_| value.write().push(AttachmentForm::default()), "+ Attach asset" }
            p { class: "small muted", "Choose a file, Git checkout or named secret and its destination. Secret files default to 0600. Files are installed on boot; custom images must support boot file installation." }
        }
    }
}
#[cfg(test)]
mod tests;
