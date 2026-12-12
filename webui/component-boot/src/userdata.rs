use crate::preview::AssetPreview;
use dioxus::prelude::*;
use firemage_webui_component_asset_attachments::AssetPicker;
use firemage_webui_component_code::{CodeEditor, Syntax, is_likely_text};
use firemage_webui_component_controls::{Info, Notice};
use firemage_webui_provider_api::get;
use firemage_wire::{FileAsset, USERDATA_MAX_BYTES};
use serde_json::{Value, json};

/// Inline script or asset radios, then the script editor or a text asset picker with a preview.
/// The textarea keeps `id`; the picker uses `{id}-asset`. `show_legend` titles the radios.
#[component]
pub fn UserdataSource(
    id: String,
    script: Signal<String>,
    asset: Signal<String>,
    from_asset: Signal<bool>,
    #[props(default)] refresh: Option<Signal<firemage_wire::AssetRefreshPolicy>>,
    #[props(default = 8)] rows: u32,
    #[props(default = true)] show_legend: bool,
    #[props(default)] new_tab: bool,
) -> Element {
    let mut asset = asset;
    let mut from_asset = from_asset;
    let assets = use_resource(|| async {
        serde_json::from_value::<Vec<FileAsset>>(get("/v1/assets").await?)
            .map_err(|e| e.to_string())
    });
    rsx! {
        style { {include_str!("style.css")} }
        fieldset { class: "userdata-source", "aria-label": "Userdata source",
            if show_legend { legend { "Userdata" } }
            div { class: "radio-group", role: "radiogroup",
                for (value, label) in [(false, "Inline script"), (true, "Asset")] {
                    label {
                        input { r#type: "radio", name: "{id}-source", checked: from_asset() == value,
                            onchange: move |_| { from_asset.set(value); if !value && let Some(mut refresh) = refresh { refresh.set(Default::default()); } } }
                        "{label}"
                    }
                }
            }
        }
        if from_asset() {
            match assets.read().as_ref() {
                None => rsx! { p { class: "small muted", role: "status", "Loading assets…" } },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                Some(Ok(rows)) => {
                    let (candidates, hidden) = candidates(rows, &asset());
                    rsx! {
                        AssetPicker { id: "{id}-asset", label: "Userdata asset", selected: asset(), rows: candidates,
                            note: hidden_note(hidden), onselect: move |chosen| {
                                let remote = assets.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == chosen && row.source_kind == firemage_wire::AssetSourceKind::Url));
                                if !remote && let Some(mut refresh) = refresh { refresh.set(Default::default()); }
                                asset.set(chosen);
                            } }
                    }
                }
            }
            if let Some(mut refresh) = refresh {
                if assets.read().as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|rows| rows.iter().any(|row| row.id == asset() && row.source_kind == firemage_wire::AssetSourceKind::Url)) {
                    div { class: "field",
                        div { class: "secret-field-label", label { r#for: "{id}-refresh", "Refresh userdata source" }
                            Info { title: "Refresh userdata source", "Download a fresh script before each preparation or start. A failed download blocks the operation. Cached uses the latest successful shared cache. Saving the VM does not download the script." } }
                        select { id: "{id}-refresh", value: if refresh() == firemage_wire::AssetRefreshPolicy::OnStart { "on_start" } else { "cached" },
                            onchange: move |e| refresh.set(if e.value() == "on_start" { firemage_wire::AssetRefreshPolicy::OnStart } else { firemage_wire::AssetRefreshPolicy::Cached }),
                            option { value: "cached", "Use cached version" }
                            option { value: "on_start", "Refresh on prepare/start" }
                        }
                    }
                }
            }
            if !asset().is_empty() {
                for selected in [asset()] {
                    AssetPreview { key: "{selected}", id: selected, view_id: "{id}-preview", new_tab }
                }
            }
            p { class: "small muted", "Read-only. Asset edits reach every VM using it on its next start." }
        } else {
            CodeEditor { label: "Userdata", show_label: false, id, value: script, syntax: Syntax::Shell, rows }
        }
    }
}

/// Assets a userdata source may use (likely text up to 4 MiB, plus the current choice) and how
/// many others the picker hides.
pub fn candidates(rows: &[FileAsset], selected: &str) -> (Vec<FileAsset>, usize) {
    let (shown, hidden): (Vec<_>, Vec<_>) = rows.iter().cloned().partition(|row| {
        row.source_kind != firemage_wire::AssetSourceKind::Git
            && (row.id == selected
                || (row.size_bytes <= USERDATA_MAX_BYTES && is_likely_text(&row.filename)))
    });
    (shown, hidden.len())
}

fn hidden_note(hidden: usize) -> String {
    match hidden {
        0 => "Text assets up to 4 MiB.".into(),
        1 => "Text assets up to 4 MiB. 1 other hidden.".into(),
        count => format!("Text assets up to 4 MiB. {count} others hidden."),
    }
}

/// Sets `userdata` or `userdata_asset` on `spec` from the source fields and removes the other.
/// A draft keeps an empty asset so dialogs opened from it stay on Asset; a saved spec may not.
pub fn apply_userdata(
    spec: &mut Value,
    from_asset: bool,
    script: &str,
    asset: &str,
    is_draft: bool,
) -> Result<(), String> {
    let Some(fields) = spec.as_object_mut() else {
        return Err("VM definition must be an object.".into());
    };
    fields.remove("userdata");
    fields.remove("userdata_asset");
    if !from_asset {
        fields.remove("userdata_asset_refresh");
    }
    if from_asset {
        if asset.is_empty() && !is_draft {
            return Err("Choose a userdata asset or switch to Inline script.".into());
        }
        fields.insert("userdata_asset".into(), json!(asset));
    } else if !script.is_empty() {
        fields.insert("userdata".into(), json!(script));
    }
    Ok(())
}
