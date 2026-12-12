use dioxus::prelude::*;
use firemage_webui_component_controls::RowDisclosure;

/// Catalog table of `CatalogRow`s; adds the trailing chevron column header.
#[component]
pub fn CatalogTable(headers: &'static [&'static str], children: Element) -> Element {
    rsx! {
        div { class: "catalog-table-scroll", role: "region", "aria-label": "Resource table", tabindex: "0",
        table { class: "catalog-table",
            thead { tr {
                for header in headers { th { "{header}" } }
                th { "" }
            } }
            tbody { {children} }
        }
        }
    }
}

/// Selectable row: the label links to `href`; the row and its chevron call `ontoggle`.
/// `children` are the cells between the label and the chevron.
#[component]
pub fn CatalogRow(
    label: String,
    href: String,
    open: bool,
    toggle_title: String,
    ontoggle: EventHandler<()>,
    #[props(default)] detail: String,
    children: Element,
) -> Element {
    rsx! {
        tr { class: if open { "vm-row selected" } else { "vm-row" }, onclick: move |_| ontoggle.call(()),
            td {
                Link { class: "table-link", to: href, "aria-expanded": "{open}",
                    onclick: move |event: MouseEvent| event.stop_propagation(), "{label}" }
                if !detail.is_empty() { div { class: "small muted", "{detail}" } }
            }
            {children}
            td { class: "vm-row-chevron",
                RowDisclosure { open, label: format!("Toggle {label} details"), title: toggle_title,
                    onclick: move |_| ontoggle.call(())
                }
            }
        }
    }
}

/// Muted note below a catalog list; `children` may add an information button.
#[component]
pub fn CatalogNote(text: String, children: Element) -> Element {
    rsx! {
        div { class: "catalog-note",
            p { class: "small muted", "{text}" }
            {children}
        }
    }
}
