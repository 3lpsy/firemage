//! Path and query helpers for `WebHistory` routes.

/// Splits a route string into its path (without leading `/` or `#`) and its query (without `?`).
pub fn split_route_query(route: &str) -> (&str, &str) {
    let route = route.trim_start_matches('#').trim_start_matches('/');
    route.split_once('?').unwrap_or((route, ""))
}

/// Normalizes a route target to a leading-slash path, preserving any query string.
pub fn normalize_path(target: &str) -> String {
    let (path, query) = split_route_query(target);
    let base = if path.is_empty() {
        "/".to_owned()
    } else {
        format!("/{path}")
    };
    if query.is_empty() {
        base
    } else {
        format!("{base}?{query}")
    }
}

pub(crate) fn current_location() -> String {
    let Some(location) = web_sys::window().map(|window| window.location()) else {
        return "/".to_owned();
    };
    let pathname = location.pathname().unwrap_or_else(|_| "/".to_owned());
    let search = location.search().unwrap_or_default();
    if search.is_empty() {
        pathname
    } else {
        format!("{pathname}{search}")
    }
}

/// The query of the current URL (without `?`), empty when absent.
pub fn route_query() -> String {
    split_route_query(&current_location()).1.to_owned()
}

/// The path of the current URL without leading `/` or query.
pub fn route_path() -> String {
    split_route_query(&current_location()).0.to_owned()
}

/// Rewrites the current URL's query string in place without pushing history.
pub fn replace_route_query(query: &str) {
    let path = route_path();
    let base = if path.is_empty() {
        "/".to_owned()
    } else {
        format!("/{path}")
    };
    let url = if query.is_empty() {
        base
    } else {
        format!("{base}?{query}")
    };
    if let Some(history) = web_sys::window().and_then(|window| window.history().ok()) {
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url));
    }
}
