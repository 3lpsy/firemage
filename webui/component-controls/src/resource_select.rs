use crate::{Pager, use_pagination};
use dioxus::prelude::*;

/// Small catalogs stay native; large catalogs search all options and page the matches.
#[component]
pub fn ResourceSelect(
    id: String,
    value: String,
    options: Vec<(String, String)>,
    onchange: EventHandler<String>,
    #[props(default = "Choose an option".to_owned())] placeholder: String,
    #[props(default)] disabled: bool,
    #[props(default)] disabled_options: Vec<String>,
    #[props(default)] required: bool,
    #[props(default)] unavailable_disabled: bool,
    #[props(default)] aria_label: Option<String>,
) -> Element {
    let mut search = use_signal(String::new);
    let pagination = use_pagination(search());
    let searchable = options.len() > 25;
    let query = search().to_lowercase();
    let matches: Vec<_> = options
        .iter()
        .filter(|(id, label)| {
            !searchable
                || label.to_lowercase().contains(&query)
                || id.to_lowercase().contains(&query)
        })
        .collect();
    let shown = if searchable {
        pagination.slice(&matches)
    } else {
        &matches
    };
    let selected = options.iter().find(|(id, _)| id == &value);
    let pinned = selected.filter(|(id, _)| !shown.iter().any(|(shown, _)| shown == id));
    rsx! {
        if searchable {
            input { id: "{id}-search", r#type: "search", "aria-label": "Search {placeholder}",
                placeholder: "Search options", value: search(), disabled,
                oninput: move |event| search.set(event.value()) }
        }
        select { id, value: value.clone(), disabled, required, "aria-label": aria_label,
            onchange: move |event| onchange.call(event.value()),
            option { value: "", selected: value.is_empty(), "{placeholder}" }
            if !value.is_empty() && selected.is_none() { option { value: value.clone(), selected: true, disabled: unavailable_disabled, "Unavailable: {value}" } }
            if let Some((id, label)) = pinned { option { value: id.clone(), selected: true, disabled: disabled_options.contains(id), "{label}" } }
            for (id, label) in shown.iter().copied() { option { key: "{id}", value: id.clone(), selected: id == &value, disabled: disabled_options.contains(id), "{label}" } }
        }
        if searchable {
            Pager { pagination, total: matches.len(), resource_total: options.len(), busy: disabled, label: "Option pages" }
        }
    }
}
