use crate::{Icon, Info};
use dioxus::prelude::*;

/// Keeps section titles, help dialogs and actions on a shared, wrapping row.
#[component]
pub fn SectionHeading(
    title: String,
    help: Option<Element>,
    help_title: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "heading compact vm-tab-heading section-heading",
            h3 { "{title}"
                if let Some(help) = help {
                    Info { title: help_title.unwrap_or_else(|| title.clone()), {help} }
                }
            }
            div { class: "actions wrap", {children} }
        }
    }
}

#[component]
pub fn IconButton(
    icon: String,
    label: String,
    #[props(default)] disabled: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button { class: "icon-button", r#type: "button", title: "{label}",
            "aria-label": "{label}", disabled, onclick,
            Icon { name: icon, size: 16 }
        }
    }
}

/// Table folds share the same direction, accessible state and click isolation.
#[component]
pub fn RowDisclosure(
    open: bool,
    label: String,
    title: Option<String>,
    #[props(default)] controls: String,
    #[props(default)] class: String,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button { class: "icon-button {class}", r#type: "button", title: title.unwrap_or_else(|| label.clone()),
            "aria-label": "{label}", "aria-expanded": open,
            "aria-controls": if controls.is_empty() { None } else { Some(controls) },
            onclick: move |event| { event.stop_propagation(); onclick.call(event); },
            Icon { name: if open { "chevron-down" } else { "chevron-right" }, size: 16 }
        }
    }
}
