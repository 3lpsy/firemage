use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get, upload};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{FileAsset, FileAssetLimits, FileAssetReplace, Vm, VmState};
use std::rc::Rc;

// A file chosen in the browser: its name and bytes, or the reason it could not be read.
pub type FileRead = Result<(String, Rc<Vec<u8>>), String>;

// Replace an asset's bytes in place; attachments keep the asset ID and alias.
#[component]
pub fn ReplaceFile(
    asset: FileAsset,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let auth = use_auth();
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
                    .filter(|vm| vm.spec.attachments.iter().any(|a| a.asset_id == id))
                    .map(|vm| (vm.spec.name, vm.state))
                    .collect::<Vec<_>>(),
            )
        }
    });
    let mut file = use_signal(|| None::<(String, Rc<Vec<u8>>)>);
    let reading = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let path = format!("/v1/assets/{}/content", encode(&asset.id));
    rsx! {
        Modal { title: "Replace asset file", onclose: move |_| { if !busy() && !reading() { onclose.call(()); } },
            form { id: "asset-replace-section", class: "modal-form", onsubmit: move |event| {
                event.prevent_default();
                if busy() || reading() { return; }
                let Some((filename, bytes)) = file.read().clone() else { error.set("Choose a replacement file.".into()); return; };
                let input = FileAssetReplace { filename: Some(filename) };
                if let Err(message) = input.validate() { error.set(message.to_string()); return; }
                let path = format!("{path}?filename={}", encode(input.filename.as_deref().unwrap_or_default()));
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match upload(&path, &bytes, &auth.csrf()).await { Ok(_) => onsaved.call(()), Err(message) => error.set(message) }
                    busy.set(false);
                });
            },
                div { class: "modal-form-body",
                    Notice { message: error() }
                    p { class: "muted", "Replace the contents of ", strong { "{asset.alias}" }, " ({asset.filename}, {crate::size_label(asset.size_bytes)}). The asset keeps its ID and alias." }
                    FilePicker { id: "asset-replace-file", maximum, disabled: busy(), reading,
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
                    button { r#type: "button", disabled: busy() || reading(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy() || reading() || file.read().is_none(),
                        if busy() { "Replacing…" } else if reading() { "Reading file…" } else { "Replace file" }
                    }
                }
            }
        }
    }
}

// Browser file input that reads the chosen file into memory within the server's size limit.
#[component]
pub fn FilePicker(
    id: String,
    maximum: Option<u64>,
    disabled: bool,
    mut reading: Signal<bool>,
    onfile: EventHandler<FileRead>,
) -> Element {
    rsx! {
        label { class: "field", r#for: id.clone(), span { "File" }
            input { id, r#type: "file", required: true, disabled: disabled || reading() || maximum.is_none(), onchange: move |event| {
                let Some(file) = event.files().into_iter().next() else { return; };
                let Some(maximum) = maximum else { return; };
                if file.size() > maximum { onfile.call(Err(format!("Asset uploads are limited to {}.", crate::size_label(maximum)))); return; }
                reading.set(true);
                spawn(async move {
                    onfile.call(match file.read_bytes().await {
                        Ok(value) => Ok((file.name(), Rc::new(value.to_vec()))),
                        Err(message) => Err(format!("Could not read file: {message}")),
                    });
                    reading.set(false);
                });
            } }
        }
    }
}
fn state_label(state: VmState) -> &'static str {
    match state {
        VmState::Defined => "defined",
        VmState::Ready => "ready",
        VmState::Starting => "starting",
        VmState::Running => "running",
        VmState::Paused => "paused",
        VmState::Stopped => "stopped",
        VmState::Failed => "failed",
        VmState::Unknown => "unknown",
    }
}
