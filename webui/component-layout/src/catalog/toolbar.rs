use dioxus::prelude::*;

/// Catalog search box; pages filter their rows with `is_search_match`.
#[component]
pub fn CatalogSearch(
    id: String,
    placeholder: String,
    label: String,
    mut value: Signal<String>,
) -> Element {
    rsx! {
        div { class: "toolbar",
            input { id, r#type: "search", placeholder, "aria-label": "{label}", value: value(),
                oninput: move |event| value.set(event.value()) }
        }
    }
}

/// Case-insensitive substring match; an empty query matches every label.
pub fn is_search_match(query: &str, label: &str) -> bool {
    label.to_lowercase().contains(&query.to_lowercase())
}
