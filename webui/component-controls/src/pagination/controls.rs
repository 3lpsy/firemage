use super::{Pagination, model::SIZES};
use dioxus::prelude::*;

#[component]
pub fn Pager(
    pagination: Pagination,
    total: usize,
    #[props(default)] resource_total: Option<usize>,
    #[props(default)] busy: bool,
    #[props(default = "Table pages".to_owned())] label: String,
) -> Element {
    use_effect(use_reactive((&total,), move |(total,)| {
        let current = pagination.current(total);
        if pagination.state.peek().page != current {
            pagination.set_page(current, total);
        }
    }));
    if resource_total.unwrap_or(total) < 10 {
        return rsx! {};
    }
    let state = *pagination.state.read();
    let current = state.current(total);
    let pages = state.pages(total);
    let range = state.range(total);
    let start = if total == 0 { 0 } else { range.start + 1 };
    let buttons = state.buttons(total);
    rsx! {
        style { {include_str!("style.css")} }
        nav { class: "table-pagination", "aria-label": label,
            label { class: "table-page-size", "Rows"
                select { "aria-label": "Rows per page", value: "{state.size}", disabled: busy,
                    onchange: move |event| { if let Ok(size) = event.value().parse() { pagination.set_size(size); } },
                    for size in SIZES { option { value: "{size}", selected: size == state.size, "{size}" } }
                }
            }
            span { class: "table-page-range", "{start} to {range.end} of {total}" }
            div { class: "table-page-buttons",
                button { r#type: "button", disabled: busy || current == 1, "aria-label": "Previous page",
                    onclick: move |_| pagination.set_page(current.saturating_sub(1), total), "Previous" }
                for (index, page) in buttons.iter().copied().enumerate() {
                    if index > 0 && page > buttons[index - 1] + 1 { span { class: "page-gap", "aria-hidden": "true", "…" } }
                    button { r#type: "button", class: if page == current { "current" } else { "" },
                        "aria-label": "Page {page}", "aria-current": if page == current { "page" } else { "false" }, disabled: busy,
                        onclick: move |_| pagination.set_page(page, total), "{page}" }
                }
                button { r#type: "button", disabled: busy || current == pages, "aria-label": "Next page",
                    onclick: move |_| pagination.set_page(current.saturating_add(1), total), "Next" }
            }
        }
    }
}
