use super::model::PageState;
use dioxus::prelude::*;

const STORAGE_KEY: &str = "firemage.table-page-size";

#[derive(Clone, Copy, PartialEq)]
pub struct Pagination {
    pub state: Signal<PageState>,
}

/// Each table owns its page; all tables use the last saved page-size preference.
pub fn use_pagination(reset_key: String) -> Pagination {
    let mut state = use_signal(|| PageState::with_size(saved_size()));
    use_effect(use_reactive((&reset_key,), move |_| state.write().page = 1));
    Pagination { state }
}

impl Pagination {
    pub fn range(self, count: usize) -> std::ops::Range<usize> {
        self.state.read().range(count)
    }

    pub fn slice<T>(self, rows: &[T]) -> &[T] {
        &rows[self.range(rows.len())]
    }

    pub fn size(self) -> usize {
        self.state.read().size
    }

    pub fn current(self, count: usize) -> usize {
        self.state.read().current(count)
    }

    pub fn set_page(mut self, page: usize, count: usize) {
        let last = self.state.read().pages(count);
        self.state.write().page = page.clamp(1, last);
    }

    pub fn set_size(mut self, size: usize) {
        let next = PageState::with_size(size);
        self.state.set(next);
        save_size(next.size);
    }
}

fn saved_size() -> usize {
    #[cfg(target_arch = "wasm32")]
    if let Some(size) = web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten())
        .and_then(|value| value.parse().ok())
    {
        return size;
    }
    10
}

fn save_size(size: usize) {
    #[cfg(target_arch = "wasm32")]
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item(STORAGE_KEY, &size.to_string());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (size, STORAGE_KEY);
}
