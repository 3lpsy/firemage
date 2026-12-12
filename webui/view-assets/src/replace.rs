use crate::text::state_label;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, upload_blob};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{FileAsset, FileAssetLimits, FileAssetReplace, Vm};
// A file chosen in the browser, or the reason it cannot be uploaded.
pub type FileRead = Result<web_sys::File, String>;

// Replace an asset's bytes in place; attachments keep the asset ID and alias.
#[component]
pub fn ReplaceFile(
    asset: FileAsset,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let credential_usage = crate::credential_usage::use_credential_usage(asset.id.clone());
    let can_replace = crate::credential_usage::is_unreferenced(credential_usage);
    let limits = use_resource(|| async {
        serde_json::from_value::<FileAssetLimits>(get("/v1/assets/limits").await?)
            .map_err(|error| format!("Could not read asset size limit: {error}"))
    });
    let maximum = limits
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|limits| limits.max_bytes);
    let id = asset.id.clone();
    let attached = use_resource(move || {
        let id = id.clone();
        async move {
            let vms = serde_json::from_value::<Vec<Vm>>(get("/v1/vms").await?)
                .map_err(|error| format!("Could not read VMs: {error}"))?;
            Ok::<_, String>(
                vms.into_iter()
                    .filter(|vm| vm.spec.asset_ids().any(|asset| asset == id))
                    .map(|vm| (vm.spec.name, vm.state))
                    .collect::<Vec<_>>(),
            )
        }
    });
    let mut file = use_signal(|| None::<web_sys::File>);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let path = format!("/v1/assets/{}/content", encode(&asset.id));
    rsx! {
        Modal { title: "Replace asset file", onclose: move |_| { if !busy() { onclose.call(()); } },
            form { id: "asset-replace-section", class: "modal-form", onsubmit: move |event| {
                event.prevent_default();
                if busy() || !crate::credential_usage::is_unreferenced(credential_usage) { return; }
                let Some(picked) = file.read().clone() else { error.set("Choose a replacement file.".into()); return; };
                let input = FileAssetReplace { filename: Some(picked.name()) };
                if let Err(message) = input.validate() { error.set(message.to_string()); return; }
                let path = format!("{path}?filename={}", encode(input.filename.as_deref().unwrap_or_default()));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match upload_blob("PUT", &path, &picked, &auth.csrf()).await { Ok(_) => onsaved.call(()), Err(message) => error.set(message) }
                    busy.set(false);
                });
            },
                div { class: "modal-form-body",
                    Notice { message: error() }
                    crate::credential_usage::CredentialUsage { usage: credential_usage }
                    p { class: "muted", "Replace the contents of ", strong { "{asset.alias}" }, " ({asset.filename}, {size(asset.size_bytes)}). The asset keeps its ID and alias." }
                    FilePicker { id: "asset-replace-file", maximum, disabled: busy() || !can_replace,
                        onfile: move |result: FileRead| match result {
                            Ok(value) => { file.set(Some(value)); error.set(String::new()); }
                            Err(message) => { file.set(None); error.set(message); }
                        }
                    }
                    match attached.read().as_ref() {
                        Some(Ok(vms)) if vms.is_empty() => rsx! { p { class: "small muted", "No VMs attach this asset." } },
                        Some(Ok(vms)) => rsx! {
                            p { class: "small", "VMs attaching this asset pick up the new file on their next start:" }
                            ul { class: "small mono", for (name, state) in vms.iter() { li { key: "{name}", "{name} ({state_label(*state)})" } } }
                            p { class: "small muted", "Running or paused VMs keep the current file until they stop and start again." }
                        },
                        Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                        None => rsx! { p { class: "small muted", role: "status", "Checking VM attachments…" } },
                    }
                }
                div { class: "actions end",
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || !can_replace || file.read().is_none(),
                        if busy() { "Replacing…" } else { "Replace file" }
                    }
                }
            }
        }
    }
}

// Browser file input that checks the chosen file against the server's size limit; the file
// stays in the browser and uploads as a blob, never read into WASM memory.
#[component]
pub fn FilePicker(
    id: String,
    maximum: Option<u64>,
    disabled: bool,
    onfile: EventHandler<FileRead>,
) -> Element {
    let picker = id.clone();
    rsx! {
        label { class: "field", r#for: id.clone(), span { "File" }
            input { id, r#type: "file", required: true, disabled: disabled || maximum.is_none(), onchange: move |_| {
                let Some(file) = firemage_webui_provider_api::picked_file(&picker) else { return; };
                let Some(maximum) = maximum else { return; };
                if file.size() > maximum as f64 { onfile.call(Err(format!("Asset uploads are limited to {}.", size(maximum)))); return; }
                onfile.call(Ok(file));
            } }
        }
    }
}
