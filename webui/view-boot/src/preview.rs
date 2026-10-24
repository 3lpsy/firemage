use dioxus::prelude::*;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_component_controls::{Icon, size};
use firemage_webui_provider_api::{encode, get};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::FileAssetText;

/// A userdata asset's file details, an Open asset link for administrators and its highlighted
/// text, read-only. `new_tab` keeps a form's draft open behind the link.
#[component]
pub fn AssetPreview(
    id: String,
    view_id: String,
    #[props(default)] new_tab: bool,
    #[props(default)] edit: bool,
) -> Element {
    let admin = use_auth().is_admin();
    let path = format!("/v1/assets/{}/text", encode(&id));
    let text = use_resource(move || {
        let path = path.clone();
        async move {
            serde_json::from_value::<FileAssetText>(get(&path).await?).map_err(|e| e.to_string())
        }
    });
    let read = text.read();
    let Some(result) = read.as_ref() else {
        return rsx! { p { class: "small muted", role: "status", "Loading asset…" } };
    };
    let Ok(text) = result else {
        return rsx! { p { class: "small muted", id: "{view_id}-head", "Asset outside your library." } };
    };
    let asset = &text.asset;
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "preview-head", id: "{view_id}-head",
            span { class: "small muted",
                strong { class: "mono", "{asset.alias}" } " · "
                span { class: "mono", "{asset.filename}" } " · {size(asset.size_bytes)} · sha256 "
                span { class: "mono", title: "{asset.sha256}", "{asset.sha256.get(..12).unwrap_or_default()}" }
            }
            if admin {
                a { class: "open-asset", href: "#assets/{encode(&id)}", target: if new_tab { "_blank" } else { "" }, rel: "noopener",
                    if edit && text.text.is_some() { "Edit asset" } else { "Open asset" } Icon { name: "external", size: 13 }
                }
            }
        }
        match &text.text {
            Some(editable) => rsx! {
                CodeView { id: "{view_id}", source: editable.content.clone(), syntax: Syntax::Shell, class: "userdata-preview" }
            },
            None => rsx! {
                p { class: "small muted", "Preview unavailable: {text.reason.map(|reason| reason.to_string()).unwrap_or_default()}." }
            },
        }
    }
}
