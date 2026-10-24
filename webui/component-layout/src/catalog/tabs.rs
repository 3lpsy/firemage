use dioxus::prelude::*;

/// One catalog tab. `path` is passed to `onselect`; `count` shows once its list loads.
#[derive(Clone, PartialEq)]
pub struct CatalogTab {
    pub label: &'static str,
    pub path: &'static str,
    pub count: Option<usize>,
    pub active: bool,
}

/// Tab bar whose button text starts with the label, followed by an optional count.
#[component]
pub fn CatalogTabs(tabs: Vec<CatalogTab>, onselect: EventHandler<&'static str>) -> Element {
    rsx! {
        div { class: "tabs",
            for tab in tabs {
                button { key: "{tab.path}", class: if tab.active { "active" } else { "" },
                    onclick: move |_| onselect.call(tab.path),
                    "{tab.label}"
                    if let Some(count) = tab.count { span { class: "count", "{count}" } }
                }
            }
        }
    }
}
