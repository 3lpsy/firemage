use super::*;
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
