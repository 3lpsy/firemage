//! Uploaded file library, alias management and the text asset page.
mod credential_usage;
mod editor;
mod library;
mod replace;
mod source;
mod text;
mod upload;
use dioxus::prelude::*;

/// `#assets` lists the library; `#assets/{id}` opens one asset's page.
#[component]
pub fn Assets() -> Element {
    let path = firemage_webui_routes::use_asset_path();
    let path = path();
    rsx! {
        if path.is_empty() {
            library::Library {}
        } else {
            for id in [path] {
                text::AssetPage { key: "{id}", id }
            }
        }
    }
}

mod remote_replace;
