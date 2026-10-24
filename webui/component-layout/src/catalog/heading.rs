use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;

/// Catalog title row: category eyebrow, title, refresh icon and, when `oncreate` is set, the
/// tab's primary create action.
#[component]
pub fn CatalogHeading(
    eyebrow: String,
    title: String,
    refresh_label: String,
    onrefresh: EventHandler<()>,
    #[props(default)] create_label: String,
    oncreate: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        div { class: "heading",
            div {
                div { class: "eyebrow", "{eyebrow}" }
                h1 { "{title}" }
            }
            div { class: "actions",
                button { class: "icon-button", title: "{refresh_label}", "aria-label": "{refresh_label}",
                    onclick: move |_| onrefresh.call(()),
                    Icon { name: "refresh", size: 16 }
                }
                if let Some(oncreate) = oncreate {
                    button { class: "primary", onclick: move |_| oncreate.call(()),
                        Icon { name: "plus", size: 16 }
                        "{create_label}"
                    }
                }
            }
        }
    }
}
