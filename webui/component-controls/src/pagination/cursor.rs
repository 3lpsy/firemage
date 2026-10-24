use super::{Pagination, model::SIZES, use_pagination};
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub struct CursorPagination {
    pub pages: Signal<Vec<Option<i64>>>,
    pub index: Signal<usize>,
    pub pagination: Pagination,
}

/// Cursor histories fetch one bounded page; previously visited pages remain reachable.
pub fn use_cursor_pagination(reset_key: String) -> CursorPagination {
    let pagination = use_pagination(reset_key.clone());
    let mut pages = use_signal(|| vec![None]);
    let mut index = use_signal(|| 0);
    let size = pagination.size();
    use_effect(use_reactive((&reset_key, &size), move |_| {
        pages.set(vec![None]);
        index.set(0);
    }));
    CursorPagination {
        pages,
        index,
        pagination,
    }
}
impl CursorPagination {
    pub fn before(self) -> Option<i64> {
        self.pages.read().get((self.index)()).copied().flatten()
    }
    pub fn size(self) -> usize {
        self.pagination.size()
    }
    pub fn reset(mut self) {
        self.pages.set(vec![None]);
        self.index.set(0);
    }
    pub fn next(mut self, cursor: i64) {
        let index = (self.index)();
        self.pages.write().truncate(index + 1);
        self.pages.write().push(Some(cursor));
        self.index.set(index + 1);
    }
}

#[component]
pub fn CursorPager(
    mut pagination: CursorPagination,
    count: usize,
    next: Option<i64>,
    #[props(default)] busy: bool,
    #[props(default)] resource_total: Option<u64>,
) -> Element {
    let index = (pagination.index)();
    if index == 0 && resource_total.map_or(count < 10 && next.is_none(), |total| total < 10) {
        return rsx! {};
    }
    let size = pagination.size();
    let known_pages = pagination.pages.read().len();
    let buttons = super::PageState {
        page: index + 1,
        size: 1,
    }
    .buttons(known_pages);
    rsx! {
        style { {include_str!("style.css")} }
        nav { class: "table-pagination", "aria-label": "Event pages",
            label { class: "table-page-size", "Rows"
                select { "aria-label": "Rows per page", value: "{size}", disabled: busy,
                    onchange: move |event| { if let Ok(size) = event.value().parse() { pagination.pagination.set_size(size); pagination.reset(); } },
                    for choice in SIZES { option { value: "{choice}", selected: choice == size, "{choice}" } }
                }
            }
            span { class: "table-page-range", "Page {index + 1} · {count} rows" }
            div { class: "table-page-buttons",
                button { r#type: "button", disabled: busy || index == 0, onclick: move |_| pagination.index.set(index.saturating_sub(1)), "Previous" }
                for page in buttons {
                    button { r#type: "button", class: if page == index + 1 { "current" } else { "" },
                        "aria-label": "Page {page}", "aria-current": if page == index + 1 { "page" } else { "false" }, disabled: busy,
                        onclick: move |_| pagination.index.set(page - 1), "{page}" }
                }
                button { r#type: "button", disabled: busy || next.is_none(), onclick: move |_| { if let Some(cursor) = next { pagination.next(cursor); } }, "Next" }
            }
        }
    }
}
