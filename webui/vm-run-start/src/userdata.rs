use dioxus::prelude::*;
use firemage_webui_provider_api::get;

/// Names the VM's userdata asset above the override editor: it runs unless the run overrides it.
#[component]
pub fn AssetNote(id: String) -> Element {
    let alias = use_resource(move || {
        let id = id.clone();
        async move {
            get("/v1/assets").await.ok().and_then(|rows| {
                let row = rows
                    .as_array()?
                    .iter()
                    .find(|row| row["id"] == id.as_str())?;
                row["alias"].as_str().map(str::to_owned)
            })
        }
    });
    let alias = alias
        .read()
        .clone()
        .flatten()
        .unwrap_or_else(|| "The userdata asset".into());
    rsx! {
        p { class: "small muted", id: "run-userdata-asset-note", "{alias} runs unless you enter an override." }
    }
}
