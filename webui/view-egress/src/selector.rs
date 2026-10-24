use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Info, Notice};
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

#[component]
pub fn CatalogSelect(
    kind: &'static str,
    label: String,
    id: String,
    selected: String,
    onchange: EventHandler<String>,
    oncreate: Option<EventHandler<()>>,
    #[props(default)] owner: String,
    #[props(default)] upstream: bool,
    #[props(default)] compact: bool,
    #[props(default)] shared_options: Option<Resource<Result<Value, String>>>,
) -> Element {
    let local_options = use_resource(move || async move {
        if shared_options.is_some() {
            Ok(Value::Null)
        } else {
            get(&format!("/v1/egress/{kind}")).await
        }
    });
    let mut options = shared_options.unwrap_or(local_options);
    let mut search = use_signal(String::new);
    let mut searching = use_signal(|| !compact);
    let filtered = options
        .read()
        .as_ref()
        .and_then(|v| v.as_ref().ok())
        .map(crate::catalog_model::rows)
        .unwrap_or_default()
        .into_iter()
        .filter(|row| owner.is_empty() || text(row, "owner_id") == owner)
        .collect::<Vec<Value>>();
    let pagination = firemage_webui_component_controls::use_pagination(search());
    let matching: Vec<_> = filtered
        .iter()
        .filter(|row| {
            text(row, "alias")
                .to_lowercase()
                .contains(&search().to_lowercase())
        })
        .collect();
    let shown = if filtered.len() > 25 {
        pagination.slice(&matching)
    } else {
        &matching
    };
    let loaded = options.read().as_ref().is_some_and(Result::is_ok);
    let found = selected.is_empty() || filtered.iter().any(|row| text(row, "id") == selected);
    let selected_label = filtered
        .iter()
        .find(|row| text(row, "id") == selected)
        .map(|row| text(row, "alias"));
    rsx! {
        div { class: "field",
            div { class: "secret-field-label",
                label { r#for: "{id}", "{label}" }
                if upstream {
                    Info { title: "Upstream proxy", "Choose Direct or an owned upstream proxy for this destination. Proxy failures never fall back to direct access. Destination CIDRs constrain every route." }
                }
                if compact {
                    button { r#type: "button", class: "secret-field-action egress-proxy-search", title: "Search {label}", "aria-label": "Search {label}", "aria-expanded": "{searching}",
                        onclick: move |_| { searching.toggle(); if !searching() { search.set(String::new()); } },
                        svg { width: 15, height: 15, view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.6", "aria-hidden": "true", path { d: "M16 10A6 6 0 1 1 4 10A6 6 0 0 1 16 10M15 15L21 21" } }
                    }
                }
                if let Some(oncreate) = oncreate {
                    button { r#type: "button", class: "secret-field-action", title: "Create {label}", "aria-label": "Create {label}", onclick: move |_| oncreate.call(()), Icon { name: "plus", size: 15 } }
                }
                button { r#type: "button", class: "secret-field-action", title: "Refresh {label}", "aria-label": "Refresh {label}", onclick: move |_| options.restart(), Icon { name: "refresh", size: 15 } }
            }
            if searching() || filtered.len() > 25 {
                input { r#type: "search", class: "catalog-filter", placeholder: "Search {label}", "aria-label": "Search {label}", value: search(), oninput: move |event| search.set(event.value()) }
            }
            select { id, title: selected_label, disabled: !loaded, value: "{selected}", onchange: move |event| onchange.call(event.value()),
                option { value: "", selected: selected.is_empty(), if upstream { "Direct" } else { "No outbound access" } }
                if let Some(row) = filtered.iter().find(|row| text(row,"id") == selected && !shown.iter().any(|shown|text(shown,"id") == selected)) { option { value: selected.clone(), selected: true, {text(row, "alias")} } }
                for row in shown.iter().copied() {
                    option { value: text(row,"id"), selected: text(row,"id") == selected, "{text(row, \"alias\")}" }
                }
                if !found { option { value: "{selected}", selected: true, disabled: true, "Selected resource unavailable" } }
            }
            if filtered.len() > 25 { firemage_webui_component_controls::Pager { pagination, total: matching.len(), resource_total: filtered.len(), label: "Option pages" } }
            if options.read().is_none() { span { class: "small muted", role: "status", "Loading choices…" } }
            if let Some(Err(error)) = options.read().as_ref() { Notice { message: error.clone() } }
        }
    }
}
