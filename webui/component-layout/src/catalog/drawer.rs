use dioxus::prelude::*;
use firemage_webui_component_controls::Icon;

/// List and inspector grid. The inspector sits beside the list and stacks below it on
/// narrow windows.
#[component]
pub fn CatalogLayout(open: bool, drawer: Element, children: Element) -> Element {
    rsx! {
        div { class: if open { "catalog with-drawer" } else { "catalog" },
            div { {children} }
            {drawer}
        }
    }
}

/// Inspector frame with a compact title and an icon close control.
#[component]
pub fn CatalogDrawer(
    title: String,
    label: String,
    close_label: String,
    onclose: EventHandler<()>,
    #[props(default)] inline: bool,
    children: Element,
) -> Element {
    rsx! {
        aside { class: if inline { "mount-detail" } else { "catalog-drawer" }, "aria-label": "{label}",
            div { class: "heading compact",
                h2 { "{title}" }
                button { class: "icon-button", title: "{close_label}", "aria-label": "{close_label}",
                    onclick: move |_| onclose.call(()),
                    Icon { name: "close" }
                }
            }
            {children}
        }
    }
}

/// Inspector delete footer; `note` explains when deletion is refused.
#[component]
pub fn CatalogDelete(
    label: String,
    disabled: bool,
    #[props(default)] note: String,
    ondelete: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "catalog-delete",
            button { class: "danger subtle", disabled, onclick: move |_| ondelete.call(()), "{label}" }
            if !note.is_empty() { p { class: "small muted", "{note}" } }
        }
    }
}
