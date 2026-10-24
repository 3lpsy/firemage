use dioxus::prelude::*;
use firemage_webui_component_controls::size;
use firemage_wire::FileAsset;
use std::{collections::HashMap, rc::Rc};

/// Searchable asset dropdown. `id` names the trigger; the search box, list and options derive
/// their ids from it. `note` sits under the options, such as how many assets a filter hides.
#[component]
pub fn AssetPicker(
    id: String,
    #[props(default = "Asset".into())] label: String,
    selected: String,
    rows: Vec<FileAsset>,
    onselect: EventHandler<String>,
    #[props(default)] note: String,
) -> Element {
    let mut open = use_signal(|| false);
    let mut search = use_signal(String::new);
    let pagination = firemage_webui_component_controls::use_pagination(search());
    let mut active = use_signal(|| None::<usize>);
    let mut trigger = use_signal(|| None::<Rc<MountedData>>);
    let mut options = use_signal(HashMap::<usize, Rc<MountedData>>::new);
    let mut close = move || {
        open.set(false);
        if let Some(element) = trigger() {
            spawn(async move {
                let _ = element.set_focus(true).await;
            });
        }
    };
    use_effect(move || {
        let element = active().and_then(|index| options.read().get(&index).cloned());
        if let Some(element) = element {
            spawn(async move {
                let _ = element
                    .scroll_to_with_options(ScrollToOptions {
                        behavior: ScrollBehavior::Instant,
                        vertical: ScrollLogicalPosition::Nearest,
                        horizontal: ScrollLogicalPosition::Nearest,
                    })
                    .await;
            });
        }
    });
    let current = rows
        .iter()
        .find(|row| row.id == selected)
        .map(|row| format!("{} · {}", row.alias, row.filename))
        .unwrap_or_else(|| {
            if selected.is_empty() {
                "Choose an asset".into()
            } else {
                "Asset unavailable".into()
            }
        });
    let matching: Vec<_> = rows
        .iter()
        .filter(|row| {
            format!("{} {}", row.alias, row.filename)
                .to_lowercase()
                .contains(&search().to_lowercase())
        })
        .cloned()
        .collect();
    let resource_total = rows.len();
    let matching_total = matching.len();
    let matching = if resource_total > 25 {
        pagination.slice(&matching).to_vec()
    } else {
        matching
    };
    use_effect(move || {
        pagination.state.read();
        active.set(None);
    });
    let keyboard_rows = matching.clone();
    let (search_id, list_id) = (format!("{id}-search"), format!("{id}-options"));
    rsx! {
        div { class: "kernel-picker",
            label { class: "field", r#for: "{id}", span { "{label}" } }
            button { id: "{id}", class: "kernel-trigger", r#type: "button", onmounted: move |event| trigger.set(Some(event.data())), "aria-haspopup": "listbox", "aria-expanded": open(), "aria-controls": "{list_id}",
                onclick: move |_| { open.set(!open()); search.set(String::new()); active.set(None); },
                span { "{current}" } firemage_webui_component_controls::Icon { name: "chevron-down", size: 12 }
            }
            if !selected.is_empty() {
                firemage_webui_component_controls::ResourceSourceDetails { path: format!("/v1/assets/{}/source",firemage_webui_provider_api::encode(&selected)), href: "#assets" }
            }
            if open() {
                div { class: "kernel-dropdown", onkeydown: move |event| { if event.key() == Key::Escape { event.stop_propagation(); close(); } },
                    input { id: "{search_id}", r#type: "search", role: "combobox", autofocus: true, "aria-label": "Search available assets", "aria-expanded": "true", "aria-controls": "{list_id}", "aria-autocomplete": "list", "aria-activedescendant": active().map(|row| format!("{id}-option-{row}")), placeholder: "Search alias or filename", value: "{search}",
                        oninput: move |event| { search.set(event.value()); active.set(None); },
                        onkeydown: move |event| {
                            if !matches!(event.key(), Key::ArrowDown | Key::ArrowUp | Key::Enter) { return; }
                            event.prevent_default();
                            if keyboard_rows.is_empty() { return; }
                            let len = keyboard_rows.len();
                            match event.key() {
                                Key::ArrowDown => active.set(Some(active().map_or(0, |row| (row + 1) % len))),
                                Key::ArrowUp => active.set(Some(active().map_or(len - 1, |row| (row + len - 1) % len))),
                                Key::Enter => { onselect.call(keyboard_rows[active().unwrap_or(0).min(len - 1)].id.clone()); close(); },
                                _ => {},
                            }
                        },
                    }
                    div { id: "{list_id}", role: "listbox", "aria-label": "Available assets",
                        for (row_index, row) in matching.iter().enumerate() {
                            button { id: "{id}-option-{row_index}", r#type: "button", onmounted: move |event| { options.write().insert(row_index, event.data()); }, class: if active() == Some(row_index) { "kernel-option keyboard-active" } else { "kernel-option" }, role: "option", "aria-selected": row.id == selected,
                                onclick: { let id = row.id.clone(); move |_| { onselect.call(id.clone()); close(); } },
                                strong { "{row.alias}" }
                                span { class: "small muted", "{row.filename} · {size(row.size_bytes)}" }
                            }
                        }
                    }
                    if resource_total > 25 {
                        firemage_webui_component_controls::Pager { pagination, total: matching_total, resource_total, label: "Option pages" }
                    }
                    if matching.is_empty() { p { class: "small muted", "No matching assets. Upload files from Assets in the sidebar." } }
                    if !note.is_empty() { p { class: "small muted picker-note", "{note}" } }
                }
            }
        }
    }
}
