use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, Pager, use_pagination};
use firemage_webui_provider_api::{encode, get};

/// Search and page on the server; keep the selected resource visible between pages.
#[component]
pub fn CredentialPicker(
    id: String,
    label: String,
    endpoint: String,
    value: String,
    onchange: EventHandler<String>,
    #[props(default)] disabled: bool,
    #[props(default)] required: bool,
) -> Element {
    let mut search = use_signal(String::new);
    let pagination = use_pagination(search());
    let endpoint = use_signal(|| endpoint);
    let rows = use_resource(move || {
        let page = *pagination.state.read();
        let path = endpoint();
        let query = encode(&search());
        async move {
            get(&format!(
                "{path}{}page={}&per_page={}&search={query}",
                if path.contains('?') { "&" } else { "?" },
                page.page,
                page.size
            ))
            .await
        }
    });
    let result = rows.read().clone();
    let data = result.as_ref().and_then(|v| v.as_ref().ok());
    let items = data
        .and_then(|v| v["items"].as_array())
        .cloned()
        .unwrap_or_default();
    let options: Vec<(String, String)> = items
        .iter()
        .map(|row| {
            let id = row["id"]
                .as_str()
                .or_else(|| row["name"].as_str())
                .unwrap_or_default();
            let label = row["alias"]
                .as_str()
                .or_else(|| row["input"]["alias"].as_str())
                .or_else(|| row["name"].as_str())
                .or_else(|| row["spec"]["name"].as_str())
                .unwrap_or(id);
            (id.to_owned(), label.to_owned())
        })
        .collect();
    let mut selected_label = use_signal(|| (String::new(), String::new()));
    let title = options
        .iter()
        .find(|(id, _)| id == &value)
        .map(|(_, title)| title.clone());
    use_effect(use_reactive((&value, &title), move |(value, title)| {
        if let Some(title) = title {
            selected_label.set((value, title));
        }
    }));
    let remembered = selected_label();
    let fallback_label = if remembered.0 == value {
        remembered.1
    } else {
        value.clone()
    };
    rsx! {
        div { class: "field",
            label { r#for: "{id}", "{label}" }
            input { r#type: "search", placeholder: "Search {label}", "aria-label": "Search {label}",
                value: search(), disabled, oninput: move |event| search.set(event.value()) }
            select { id, value: value.clone(), disabled: disabled || rows.pending(), required,
                onchange: move |event| onchange.call(event.value()),
                option { value: "", selected: value.is_empty(), "Select…" }
                if !value.is_empty() && !options.iter().any(|(id, _)| id == &value) {
                    option { value: value.clone(), selected: true, "{fallback_label}" }
                }
                for (id, title) in options { option { key: "{id}", value: id.clone(), selected: id == value, "{title}" } }
            }
            if let Some(Err(message)) = &result { Notice { message: message.clone() } }
            if let Some(data) = data {
                Pager { pagination, total: data["total"].as_u64().unwrap_or(0) as usize,
                    resource_total: data["resource_total"].as_u64().unwrap_or(0) as usize, busy: rows.pending(), label: "Resource options" }
            }
        }
    }
}
