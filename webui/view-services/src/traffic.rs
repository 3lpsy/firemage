use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_services::ServiceTraffic;
use firemage_webui_provider_api::{encode, get, text};

#[component]
pub fn TrafficPage(id: String) -> Element {
    let service = use_resource({
        let id = id.clone();
        move || {
            let path = format!("/v1/service-maps/{}", encode(&id));
            async move { get(&path).await }
        }
    });
    rsx! {
        style { {firemage_webui_component_services::STYLE} }
        div { class: "heading", h1 { "Service traffic" } Link { class: "button", to: "/services", "Back to Services" } }
        match service.read().as_ref() {
            Some(Ok(row)) => rsx! { h2 { {text(&row["definition"], "alias")} } ServiceTraffic { map_id: id, enabled: row["definition"]["monitoring"] == "metadata" } },
            Some(Err(error)) => rsx! { Notice { message: error.clone() } },
            None => rsx! { p { "Loading service…" } },
        }
    }
}
